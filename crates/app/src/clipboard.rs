//! Reading an image from the system clipboard as PNG bytes.

use std::process::Command;

fn encode_png(width: usize, height: usize, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let w = u32::try_from(width).map_err(|e| e.to_string())?;
    let h = u32::try_from(height).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

fn via_arboard() -> Result<Vec<u8>, String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let img = cb.get_image().map_err(|e| e.to_string())?;
    encode_png(img.width, img.height, &img.bytes)
}

fn via_wl_paste() -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    let mut child = Command::new("wl-paste")
        .args(["--no-newline", "--type", "image/png"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    // Drain stdout on a thread so a large image cannot block the child.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).map(|_| buf)
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("wl-paste timed out".to_owned());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let out = reader
        .join()
        .map_err(|_| "reader thread panicked".to_owned())?
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("exit {status}"));
    }
    if out.is_empty() {
        return Err("empty output".to_owned());
    }
    Ok(out)
}

/// Reads the clipboard image as PNG: arboard first, then `wl-paste`.
pub fn read_clipboard_png() -> Result<Vec<u8>, String> {
    let a = match via_arboard() {
        Ok(p) => return Ok(p),
        Err(e) => e,
    };
    match via_wl_paste() {
        Ok(p) => Ok(p),
        Err(w) => Err(format!(
            "No image in the clipboard (arboard: {a}; wl-paste: {w})"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_png() {
        let p = encode_png(1, 1, &[1, 2, 3, 255]).unwrap();
        assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
        assert!(encode_png(2, 2, &[0; 4]).is_err());
    }
}
