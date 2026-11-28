// SPDX-License-Identifier: GPL-2.0-or-later

//! File I/O that differs between native and web: open dialogs, dropped
//! files and saving (a save dialog natively, a download in the browser).
//! Results of asynchronous operations arrive through an [`Inbox`].

use std::sync::{Arc, Mutex};

use egui::{Context, DroppedFileHandle};

/// A file read into memory.
pub struct LoadedFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// One-slot mailbox filled by background work and drained by the UI.
pub struct Inbox<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Inbox<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for Inbox<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }
}

impl<T> Inbox<T> {
    pub fn put(&self, value: T) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(value);
        }
    }

    pub fn take(&self) -> Option<T> {
        self.0.lock().ok().and_then(|mut slot| slot.take())
    }
}

pub type FileInbox = Inbox<Result<LoadedFile, String>>;

/// Shows an open dialog; the file (or an error) lands in `inbox`.
///
/// Natively the dialog is modal and blocks the UI thread (the main thread,
/// as macOS requires); in the browser it completes asynchronously.
pub fn open_file(ctx: &Context, filter_name: &str, extensions: &[&str], inbox: &FileInbox) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let picked = rfd::FileDialog::new()
            .add_filter(filter_name, extensions)
            .pick_file();
        if let Some(path) = picked {
            let name = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            inbox.put(
                std::fs::read(&path)
                    .map(|bytes| LoadedFile { name, bytes })
                    .map_err(|e| format!("{}: {e}", path.display())),
            );
            ctx.request_repaint();
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let dialog = rfd::AsyncFileDialog::new().add_filter(filter_name, extensions);
        let inbox = inbox.clone();
        let ctx = ctx.clone();
        spawn(async move {
            if let Some(handle) = dialog.pick_file().await {
                let name = handle.file_name();
                let bytes = handle.read().await;
                inbox.put(Ok(LoadedFile { name, bytes }));
                ctx.request_repaint();
            }
        });
    }
}

/// Reads a dropped file into `inbox`.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(
        clippy::needless_pass_by_value,
        reason = "moved into a future on the web"
    )
)]
pub fn read_dropped(ctx: &Context, file: DroppedFileHandle, inbox: &FileInbox) {
    let name = file.path().file_name().map_or_else(
        || "dropped".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    #[cfg(not(target_arch = "wasm32"))]
    {
        inbox.put(file.bytes().map(|bytes| LoadedFile { name, bytes }));
        ctx.request_repaint();
    }
    #[cfg(target_arch = "wasm32")]
    {
        let inbox = inbox.clone();
        let ctx = ctx.clone();
        spawn(async move {
            let result = file.bytes_async().await;
            inbox.put(result.map(|bytes| LoadedFile { name, bytes }));
            ctx.request_repaint();
        });
    }
}

/// File name extension of a dropped/opened file, lowercase.
pub fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or_else(String::new, |(_, ext)| ext.to_ascii_lowercase())
}

/// File name without its extension.
pub fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Saves `files` (name, bytes). Natively a save dialog asks for the first
/// file's location and the others go next to it; in the browser each file
/// is downloaded. Returns a short description, `None` if cancelled.
pub fn save_files(files: &[(String, Vec<u8>)]) -> Result<Option<String>, String> {
    let Some((first_name, _)) = files.first() else {
        return Ok(None);
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(first) = rfd::FileDialog::new().set_file_name(first_name).save_file() else {
            return Ok(None);
        };
        let mut written = Vec::new();
        for (i, (name, bytes)) in files.iter().enumerate() {
            // Companion files keep the stem chosen in the dialog.
            let path = if i == 0 {
                first.clone()
            } else {
                first.with_extension(extension(name))
            };
            std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            written.push(path.display().to_string());
        }
        Ok(Some(format!("saved {}", written.join(", "))))
    }
    #[cfg(target_arch = "wasm32")]
    {
        for (name, bytes) in files {
            web::download(name, bytes)?;
        }
        Ok(Some(format!("downloaded {first_name}")))
    }
}

#[cfg(target_arch = "wasm32")]
pub fn spawn(fut: impl std::future::Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(fut);
}

#[cfg(target_arch = "wasm32")]
mod web {
    use wasm_bindgen::JsCast as _;

    fn js_err(e: &wasm_bindgen::JsValue) -> String {
        format!("{e:?}")
    }

    /// Triggers a browser download of `bytes` as `name`.
    pub fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
        let window = web_sys::window().ok_or("no window")?;
        let document = window.document().ok_or("no document")?;
        let array = js_sys::Uint8Array::from(bytes);
        let parts = js_sys::Array::new();
        parts.push(&array);
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("application/octet-stream");
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
            .map_err(|e| js_err(&e))?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|e| js_err(&e))?;
        let anchor = document
            .create_element("a")
            .map_err(|e| js_err(&e))?
            .dyn_into::<web_sys::HtmlAnchorElement>()
            .map_err(|_| "not an anchor".to_owned())?;
        anchor.set_href(&url);
        anchor.set_download(name);
        anchor.click();
        web_sys::Url::revoke_object_url(&url).map_err(|e| js_err(&e))?;
        Ok(())
    }
}
