//! Reading attached documents on the device: PDF, Word (.docx), plain text and code.

use std::io::Read;

use talkdude_core::FileText;

/// Longest text kept from one document (the model gets the relevant parts).
const MAX_CHARS: usize = 400_000;

pub fn extract(name: &str, bytes: &[u8]) -> Result<FileText, String> {
    let lower = name.to_ascii_lowercase();
    let text = if lower.ends_with(".pdf") || bytes.starts_with(b"%PDF") {
        pdf(bytes)?
    } else if lower.ends_with(".docx") {
        docx(bytes)?
    } else if lower.ends_with(".doc") || lower.ends_with(".xls") || lower.ends_with(".ppt") {
        return Err(format!("{name}: old Office files can't be read. Save it as .docx or PDF first."));
    } else if let Some(t) = utf16(bytes) {
        // "Unicode" text from Notepad or Excel.
        t
    } else if looks_binary(bytes) {
        return Err(format!("{name}: this kind of file can't be read. Try PDF, Word (.docx) or a text file."));
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    let text = text.replace('\r', "");
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(format!("{name}: no text found (a scanned PDF has only pictures of text)."));
    }
    let truncated = text.chars().count() > MAX_CHARS;
    let text = if truncated { text.chars().take(MAX_CHARS).collect() } else { text };
    Ok(FileText { name: name.to_string(), text, truncated, native: false })
}

fn utf16(b: &[u8]) -> Option<String> {
    let le = b.starts_with(&[0xFF, 0xFE]);
    if !le && !b.starts_with(&[0xFE, 0xFF]) {
        return None;
    }
    let units: Vec<u16> = b[2..]
        .chunks_exact(2)
        .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn looks_binary(b: &[u8]) -> bool {
    let head = &b[..b.len().min(4096)];
    head.iter().filter(|&&c| c == 0).count() > 0 || std::str::from_utf8(head).is_err() && String::from_utf8_lossy(head).matches('\u{FFFD}').count() > 8
}

fn pdf(bytes: &[u8]) -> Result<String, String> {
    let data = bytes.to_vec();
    // The PDF reader can panic on broken files; keep the app alive.
    let r = std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&data));
    match r {
        Ok(Ok(t)) => Ok(tidy(&t)),
        Ok(Err(e)) => Err(format!("This PDF can't be read ({e}).")),
        Err(_) => Err("This PDF can't be read.".into()),
    }
}

fn tidy(t: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in t.lines() {
        let l = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() {
            blank += 1;
            if blank == 1 {
                out.push('\n');
            }
        } else {
            blank = 0;
            out.push_str(&l);
            out.push('\n');
        }
    }
    out
}

fn docx(bytes: &[u8]) -> Result<String, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "This Word file can't be opened.".to_string())?;
    let mut xml = String::new();
    {
        let mut f = zip.by_name("word/document.xml").map_err(|_| "This Word file has no text.".to_string())?;
        if f.size() > 60_000_000 {
            return Err("This Word file is too big.".into());
        }
        f.read_to_string(&mut xml).map_err(|e| e.to_string())?;
    }
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut out = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.name().as_ref() {
                b"w:t" => in_text = true,
                b"w:tab" => out.push('\t'),
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.name().as_ref() {
                b"w:tab" => out.push('\t'),
                b"w:br" | b"w:cr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::End(e)) => match e.name().as_ref() {
                b"w:t" => in_text = false,
                b"w:p" => out.push('\n'),
                b"w:tc" => out.push('\t'),
                _ => {}
            },
            Ok(Event::Text(t)) if in_text => {
                if let Ok(s) = t.unescape() {
                    out.push_str(&s);
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err("This Word file is damaged.".into()),
            _ => {}
        }
    }
    Ok(tidy(&out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_docx(body: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("word/document.xml", opts).unwrap();
            z.write_all(body.as_bytes()).unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn word() {
        let x = r#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body><w:p><w:r><w:t>Hello &amp; welcome</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Line </w:t><w:tab/><w:t>two</w:t></w:r></w:p></w:body></w:document>"#;
        let f = extract("a.docx", &make_docx(x)).unwrap();
        assert_eq!(f.text, "Hello & welcome\nLine two");
    }

    #[test]
    fn text_and_errors() {
        assert_eq!(extract("a.md", "# Hi\r\nthere".as_bytes()).unwrap().text, "# Hi\nthere");
        assert!(extract("a.bin", &[0, 1, 2, 0, 5]).is_err());
        assert!(extract("old.doc", b"x").unwrap_err().contains(".docx"));
        assert!(extract("bad.pdf", b"%PDF-1.4 garbage").is_err());
        assert!(extract("e.txt", b"   ").is_err());
        let mut u = vec![0xFF, 0xFE];
        for c in "Halo dunia".encode_utf16() {
            u.extend(c.to_le_bytes());
        }
        assert_eq!(extract("u.txt", &u).unwrap().text, "Halo dunia");
    }
}
