/// Gives a program its icon. Windows wants it as a compiled resource, which is simple enough to write here
/// instead of adding a library or needing the resource compiler.
fn give_icon(ico: &str) {
    println!("cargo:rerun-if-changed={ico}");
    let ico = std::fs::read(ico).expect("icon");
    let entry = |out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]| {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(32u32.to_le_bytes());
        for part in [0xffffu16, kind, 0xffff, id, 0, 0, 0x1010, 0x0409, 0, 0, 0, 0] {
            out.extend(part.to_le_bytes());
        }
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    };
    let mut res = Vec::new();
    // An empty one goes first.
    for part in [0u16, 0, 32, 0, 0xffff, 0, 0xffff, 0, 0, 0, 0, 0, 0, 0, 0, 0] {
        res.extend(part.to_le_bytes());
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let at = &ico[6 + 16 * i as usize..][..16];
        let number = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap()) as usize;
        entry(&mut res, 3, i + 1, &ico[number(&at[12..])..][..number(&at[8..12])]);
        group.extend(&at[..12]);
        group.extend((i + 1).to_le_bytes());
    }
    entry(&mut res, 14, 1, &group);
    let path = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("icon.res");
    std::fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
