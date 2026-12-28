//! Packs the Chinese, Japanese and Korean face and the emoji face, which are unpacked only when a
//! page needs them. Unpacked they would add about 6.5 MB to every program that draws.

use std::path::PathBuf;

const FACES: [(&str, &str); 2] = [
    ("NotoSansCJKsc-Fallback.otf", "cjk.z"),
    ("NotoEmoji-Regular.ttf", "emoji.z"),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    for (file, packed) in FACES {
        let face = zenith_fonts_fallback::fallback_face_by_file(file)
            .and_then(|face| face.bytes)
            .ok_or("the font crate no longer carries a face this build needs")?;
        std::fs::write(
            out.join(packed),
            miniz_oxide::deflate::compress_to_vec(face, 6),
        )?;
    }
    println!("cargo::rerun-if-changed=build.rs");
    Ok(())
}
