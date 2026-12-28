use anyhow::{ensure, Result};
use quick_xml::{events::Event, Reader};
use std::io::{Cursor, Read};
pub fn extract(data: &[u8], odt: bool) -> Result<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(data))?;
    ensure!(archive.len() <= 4096, "Too many document parts");
    let part = archive.by_name(if odt {
        "content.xml"
    } else {
        "word/document.xml"
    })?;
    let mut xml = Vec::new();
    part.take(4194305).read_to_end(&mut xml)?;
    ensure!(xml.len() <= 4194304, "Document too large");
    parse(&xml, odt)
}
fn parse(xml: &[u8], odt: bool) -> Result<String> {
    let mut reader = Reader::from_reader(xml);
    let mut active = false;
    let mut text = String::new();
    let tag = if odt { b"p" } else { b"t" };
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.local_name().as_ref() == tag => active = true,
            Event::Text(e) if active => text.push_str(&e.unescape()?),
            Event::End(e) => {
                if e.local_name().as_ref() == tag {
                    active = false
                }
                if e.local_name().as_ref() == b"p" {
                    text.push('\n')
                }
            }
            Event::DocType(_) => anyhow::bail!("Unsupported document type"),
            Event::Eof => break,
            _ => {}
        }
        ensure!(text.len() <= 32768, "Document text exceeds 32 KiB");
    }
    ensure!(!text.trim().is_empty(), "No document text");
    Ok(text)
}
#[test]
fn paragraphs() -> Result<()> {
    assert_eq!(parse(b"<w:p><w:t>A &amp; B</w:t></w:p>", false)?, "A & B\n");
    assert_eq!(parse(b"<text:p>hi</text:p>", true)?, "hi\n");
    assert!(parse(b"<!DOCTYPE a><p>test</p>", true).is_err());
    Ok(())
}
