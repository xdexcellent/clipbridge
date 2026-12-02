use crate::client_net::{compress, decompress, Bulk, Connection};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::{
    fs, io, mem,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::mpsc::{Receiver, SyncSender},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};

pub const HISTORY_LIMIT: usize = 100;
const HISTORY_BYTES: u64 = 64 * 1024 * 1024;
const INDEX: &str = "history.dat";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub address: String,
    pub code: String,
    pub slot: usize,
    pub paused: bool,
    pub device_name: String,
    pub peer_name: String,
    pub connection: Option<Connection>,
}

impl Config {
    pub fn paired(&self) -> bool {
        !self.code.is_empty()
    }

    pub fn display_name(&self) -> String {
        if clipbridge::pairing::valid_name(&self.device_name) {
            return self.device_name.clone();
        }
        std::env::var("COMPUTERNAME")
            .ok()
            .filter(|name| clipbridge::pairing::valid_name(name))
            .unwrap_or_else(|| "这台电脑".to_owned())
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Entry {
    pub id: u64,
    pub label: String,
    pub remote: bool,
    pub image: bool,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Entry {
    pub fn source_label<'a>(&'a self, peer: &'a str) -> &'a str {
        if !self.remote {
            "来自本机"
        } else if let Some(source) = self.source.as_deref() {
            source
        } else if peer.is_empty() {
            "远端"
        } else {
            peer
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_history_resolves_the_peer_name_and_new_history_keeps_its_original_name() {
        let mut entry: Entry =
            serde_json::from_str(r#"{"id":1,"label":"test","remote":true,"image":false,"size":4}"#)
                .unwrap();
        assert_eq!(entry.source_label("书房"), "书房");
        entry.source = Some("宿舍".to_owned());
        assert_eq!(entry.source_label("办公室"), "宿舍");
        entry.remote = false;
        assert_eq!(entry.source_label("办公室"), "来自本机");
    }
}

pub enum Disk {
    SaveText {
        entry: Entry,
        text: Vec<u8>,
    },
    SaveImage {
        entry: Entry,
        image: Vec<u8>,
        send: Option<tokio::sync::mpsc::Sender<Bulk>>,
    },
    Load {
        entry: Entry,
        reply: SyncSender<io::Result<Vec<u8>>>,
    },
    Clear,
}

pub fn load_config(dir: &Path) -> Config {
    read(dir, "settings.dat")
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

pub fn save_config(dir: &Path, config: &Config) -> io::Result<()> {
    write(dir, "settings.dat", &serde_json::to_vec(config)?)
}

pub fn history(dir: &Path) -> Vec<Entry> {
    let mut history: Vec<Entry> = read(dir, INDEX)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    history.truncate(HISTORY_LIMIT);
    history
}

pub fn load_entry(dir: &Path, entry: &Entry) -> io::Result<Vec<u8>> {
    let data = read(dir, &file_name(entry.id))?;
    if entry.image {
        decompress(&data)
    } else {
        Ok(data)
    }
}

pub fn load_compressed(dir: &Path, entry: &Entry) -> io::Result<Vec<u8>> {
    read(dir, &file_name(entry.id))
}

pub fn disk_worker(
    dir: PathBuf,
    initial: Vec<Entry>,
    commands: Receiver<Disk>,
    errors: SyncSender<()>,
) {
    let mut history = initial;
    for command in commands {
        let result = match command {
            Disk::SaveText { entry, text } => put(&dir, &mut history, entry, text),
            Disk::SaveImage { entry, image, send } => compress(&image).and_then(|encoded| {
                if let Some(sender) = send {
                    let _ = sender.try_send(Bulk::Image(encoded.clone()));
                }
                put(&dir, &mut history, entry, encoded)
            }),
            Disk::Load { entry, reply } => {
                let _ = reply.send(load_entry(&dir, &entry));
                continue;
            }
            Disk::Clear => {
                let result = write(&dir, INDEX, b"[]");
                if result.is_ok() {
                    for entry in history.drain(..) {
                        let _ = fs::remove_file(dir.join(file_name(entry.id)));
                    }
                }
                result
            }
        };
        if result.is_err() {
            let _ = errors.try_send(());
        }
    }
}

fn put(dir: &Path, history: &mut Vec<Entry>, mut entry: Entry, data: Vec<u8>) -> io::Result<()> {
    entry.size = data.len() as u64;
    write(dir, &file_name(entry.id), &data)?;
    let mut updated = history.clone();
    updated.insert(0, entry.clone());
    let mut size = 0;
    let mut count = 0;
    for record in &updated {
        size += record.size;
        if size > HISTORY_BYTES || count == HISTORY_LIMIT {
            break;
        }
        count += 1;
    }
    let evicted = updated.split_off(count);
    if let Err(error) = write(dir, INDEX, &serde_json::to_vec(&updated)?) {
        let _ = fs::remove_file(dir.join(file_name(entry.id)));
        return Err(error);
    }
    *history = updated;
    for record in evicted {
        let _ = fs::remove_file(dir.join(file_name(record.id)));
    }
    Ok(())
}

fn file_name(id: u64) -> String {
    format!("item-{id:016x}.dat")
}

fn read(dir: &Path, name: &str) -> io::Result<Vec<u8>> {
    dpapi(&fs::read(dir.join(name))?, false)
}

fn write(dir: &Path, name: &str, data: &[u8]) -> io::Result<()> {
    let bytes = dpapi(data, true)?;
    let temporary = dir.join(format!(".{:016x}.tmp", OsRng.next_u64()));
    let result = fs::write(&temporary, bytes).and_then(|()| fs::rename(&temporary, dir.join(name)));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn dpapi(data: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut _,
        };
        let mut output: CRYPT_INTEGER_BLOB = mem::zeroed();
        let success = if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if success == 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}
