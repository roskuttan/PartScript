//! A 3MF file for slicers: named parts at their places. It is a zip archive with the triangles as XML.
use super::mesh::Mesh;
use super::pack::{crc, zlib};
use std::fmt::Write;

/// One object of the file: the bodies of one part.
pub struct Thing<'a> { pub name: &'a str, /// It has a sheet, which has no inside.
    pub open: bool, pub meshes: Vec<Mesh> }

const TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>
"#;
const LINKS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>
"#;

/// `None` if the file would be too large for the format.
pub fn three_mf(all: &[Thing<'_>]) -> Option<Vec<u8>> { zip(&[("[Content_Types].xml", TYPES), ("_rels/.rels", LINKS), ("3D/3dmodel.model", &model(all))]) }

fn plain(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;") }

fn model(all: &[Thing<'_>]) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n<metadata name=\"Application\">kern</metadata>\n<resources>\n");
    // Writing to a text cannot fail.
    for (i, t) in all.iter().enumerate() {
        let _ = writeln!(x, "<object id=\"{}\" type=\"{}\" name=\"{}\">\n<mesh>\n<vertices>", i + 1, if t.open { "surface" } else { "model" }, plain(t.name));
        for p in t.meshes.iter().flat_map(|m| &m.points) {
            // -0 is 0.
            let [a, b, c] = [p.x, p.y, p.z].map(|v| v as f32 + 0.0);
            let _ = writeln!(x, "<vertex x=\"{a}\" y=\"{b}\" z=\"{c}\"/>");
        }
        x += "</vertices>\n<triangles>\n";
        let mut from = 0;
        for m in &t.meshes {
            for t in &m.triangles { let [a, b, c] = t.map(|k| k as usize + from); let _ = writeln!(x, "<triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\"/>"); }
            from += m.points.len();
        }
        x += "</triangles>\n</mesh>\n</object>\n";
    }
    x += "</resources>\n<build>\n";
    for i in 1..=all.len() { let _ = writeln!(x, "<item objectid=\"{i}\"/>"); }
    x + "</build>\n</model>\n"
}

fn zip(files: &[(&str, &str)]) -> Option<Vec<u8>> {
    let size = |n: usize| u32::try_from(n).ok().map(u32::to_le_bytes);
    let (mut out, mut list) = (vec![], vec![]);
    for (name, text) in files {
        // Deflate without what zlib puts around it.
        let z = zlib(text.as_bytes());
        let z = &z[2..z.len() - 4];
        // Version 2.0, no flags, deflate, and the first day that the format knows.
        let mut head = vec![20, 0, 0, 0, 8, 0, 0, 0, 33, 0];
        head.extend(crc(text.as_bytes()).to_le_bytes());
        head.extend(size(z.len())?);
        head.extend(size(text.len())?);
        head.extend((name.len() as u16).to_le_bytes());
        head.extend([0; 2]);
        list.extend(b"PK\x01\x02\x14\0");
        list.extend(&head);
        list.extend([0; 10]);
        list.extend(size(out.len())?);
        list.extend(name.as_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(z);
    }
    let at = size(out.len())?;
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    for _ in 0..2 { out.extend((files.len() as u16).to_le_bytes()); }
    out.extend(size(list.len())?);
    out.extend(at);
    out.extend([0; 2]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::pack::tests::unpack;
    use super::*;
    use kern_math::Vec3;

    #[test]
    fn a_file_holds_its_parts() {
        let tip = |z| Mesh { points: vec![Vec3::ZERO, Vec3::new(1.5, -0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, z)], triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] };
        let f = three_mf(&[Thing { name: "a<b", open: false, meshes: vec![tip(1.0), tip(2.0)] }, Thing { name: "lid", open: true, meshes: vec![tip(3.0)] }]).unwrap();
        // The last file of the archive, found by its entry in the list at the end.
        let word = |at: usize| u32::from_le_bytes(f[at..at + 4].try_into().unwrap()) as usize;
        let last = f.len() - 22 - (46 + "3D/3dmodel.model".len());
        assert!(f[last..].starts_with(b"PK\x01\x02") && f[f.len() - 22..].starts_with(b"PK\x05\x06"));
        let (at, packed, full) = (word(last + 42), word(last + 20), word(last + 24));
        assert!(f[at..].starts_with(b"PK\x03\x04") && f[at + 30..].starts_with(b"3D/3dmodel.model"));
        let mut z = vec![0x78, 0x01];
        z.extend(&f[at + 46..at + 46 + packed]);
        let text = String::from_utf8(unpack(&z)).unwrap();
        assert_eq!((text.len(), crc(text.as_bytes()) as usize), (full, word(last + 16)));
        for want in ["type=\"model\" name=\"a&lt;b\"", "type=\"surface\" name=\"lid\"", "<vertex x=\"1.5\" y=\"0\" z=\"0\"/>", "<triangle v1=\"4\" v2=\"6\" v3=\"5\"/>", "<item objectid=\"2\"/>"] { assert!(text.contains(want), "{want}\n{text}"); }
        assert_eq!(text.matches("<triangle ").count(), 12);
    }
}
