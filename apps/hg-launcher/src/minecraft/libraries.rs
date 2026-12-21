use anyhow::Result;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use zip::ZipArchive;

const MAX_NATIVE_FILE_BYTES: u64 = 128 * 1024 * 1024; // 128 MiB per native binary

/// Extracts native `.dll` libraries from a native JAR into `natives_dir`, skipping `META-INF`.
pub fn extract_native_jar(jar_path: &Path, natives_dir: &Path) -> Result<()> {
    if !jar_path.is_file() {
        return Ok(());
    }
    fs::create_dir_all(natives_dir)?;
    let file = File::open(jar_path)?;
    let mut archive = ZipArchive::new(file)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let name = entry.name()?.into_owned();
        if name.starts_with("META-INF/") {
            continue;
        }
        if !name.ends_with(".dll") && !name.ends_with(".so") && !name.ends_with(".dylib") {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let Some(file_name) = enclosed.file_name() else {
            continue;
        };
        let target = natives_dir.join(file_name);
        let mut out = File::create(&target)?;
        let written = io::copy(
            &mut (&mut entry).take(MAX_NATIVE_FILE_BYTES.saturating_add(1)),
            &mut out,
        )?;
        if written > MAX_NATIVE_FILE_BYTES {
            drop(out);
            let _ = fs::remove_file(&target);
            return Err(anyhow::anyhow!(
                "Native library entry exceeds max allowed size: {name}"
            ));
        }
    }
    Ok(())
}
