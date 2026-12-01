use std::{env, fs, path::PathBuf};

fn word(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes[..2].try_into().unwrap())
}

fn dword(bytes: &[u8]) -> usize {
    u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize
}

fn resource(output: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_le_bytes());
    output.extend_from_slice(&32u32.to_le_bytes());
    for value in [0xffff, kind, 0xffff, id] {
        output.extend_from_slice(&value.to_le_bytes());
    }
    output.extend_from_slice(&[0; 16]);
    output.extend_from_slice(data);
    output.resize(output.len().next_multiple_of(4), 0);
}

fn icon(output: &mut Vec<u8>, data: &[u8], group_id: u16, next_image_id: &mut u16) {
    assert_eq!(word(&data[2..]), 1, "expected a Windows icon");
    let count = word(&data[4..]) as usize;
    let mut group = data[..6].to_vec();
    for entry in data[6..6 + count * 16].chunks_exact(16) {
        let size = dword(&entry[8..]);
        let start = dword(&entry[12..]);
        resource(output, 3, *next_image_id, &data[start..start + size]);
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&next_image_id.to_le_bytes());
        *next_image_id += 1;
    }
    resource(output, 14, group_id, &group);
}

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resources = Vec::new();
    resource(&mut resources, 0, 0, &[]);
    let mut next_image_id = 1;
    for (path, id) in [("assets/clipbridge.ico", 101), ("assets/tray.ico", 102)] {
        println!("cargo:rerun-if-changed={path}");
        let bytes = fs::read(path).expect("application icon asset");
        icon(&mut resources, &bytes, id, &mut next_image_id);
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("clipbridge.res");
    fs::write(&output, resources).expect("write Windows icon resources");
    println!("cargo:rustc-link-arg-bin=clipbridge={}", output.display());
}
