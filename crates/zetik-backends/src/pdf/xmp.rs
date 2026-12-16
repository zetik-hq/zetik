//! Deterministic ISO 19005-2 (`PDF/A-2b`) XMP metadata packet generator.

// Rust guideline compliant 2026-10-09

use std::fmt::Write as _;

/// Builds an unfiltered UTF-8 XMP metadata packet declaring `PDF/A-2b` conformance.
///
/// Derives `xmpMM:DocumentID` and `xmpMM:InstanceID` deterministically from `digest`
/// with zero wall-clock timestamps so identical inputs always yield byte-identical PDFs.
pub(crate) fn build_pdfa2b_xmp(digest: &[u8; 32], title: &str) -> Vec<u8> {
    let doc_uuid = format_uuid_from_slice(&digest[0..16]);
    let inst_uuid = format_uuid_from_slice(&digest[16..32]);
    let escaped_title = escape_xml(title);

    // UTF-8 BOM (EF BB BF) inside `begin` is mandated by the XMP specification.
    let mut xml = String::with_capacity(1024);
    xml.push_str("<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    xml.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n");
    xml.push_str("  <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    xml.push_str("    <rdf:Description rdf:about=\"\"\n");
    xml.push_str("      xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"\n");
    xml.push_str("      xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n");
    xml.push_str("      xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"\n");
    xml.push_str("      xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n");
    xml.push_str("      xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\">\n");
    xml.push_str("      <pdfaid:part>2</pdfaid:part>\n");
    xml.push_str("      <pdfaid:conformance>B</pdfaid:conformance>\n");
    xml.push_str("      <dc:format>application/pdf</dc:format>\n");
    let _ = writeln!(
        xml,
        "      <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{escaped_title}</rdf:li></rdf:Alt></dc:title>"
    );
    xml.push_str("      <pdf:Producer>Zetik</pdf:Producer>\n");
    xml.push_str("      <xmp:CreatorTool>zetik-backends</xmp:CreatorTool>\n");
    let _ = writeln!(
        xml,
        "      <xmpMM:DocumentID>uuid:{doc_uuid}</xmpMM:DocumentID>"
    );
    let _ = writeln!(
        xml,
        "      <xmpMM:InstanceID>uuid:{inst_uuid}</xmpMM:InstanceID>"
    );
    xml.push_str("    </rdf:Description>\n");
    xml.push_str("  </rdf:RDF>\n");
    xml.push_str("</x:xmpmeta>\n");
    xml.push_str("<?xpacket end=\"r\"?>\n");
    xml.into_bytes()
}

fn format_uuid_from_slice(bytes: &[u8]) -> String {
    let mut b = [0u8; 16];
    b.copy_from_slice(&bytes[..16]);
    // Set RFC 4122 version 4 and variant bits deterministically.
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;

    let mut out = String::with_capacity(36);
    for (idx, byte) in b.iter().enumerate() {
        if matches!(idx, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}
