use std::collections::BTreeMap;
use std::fmt::Write;

use subsetter::GlyphRemapper;
use ttf_parser::{Face, GlyphId};

type Objects = BTreeMap<usize, Vec<u8>>;

pub(super) struct Fonts([Font; 2]);

struct Font {
    face: Face<'static>,
    name: &'static str,
    data: &'static [u8],
    chars: BTreeMap<char, u16>,
}

impl Fonts {
    pub fn new() -> Self {
        Self([
            Font::new(
                "NotoSansJP-Regular",
                include_bytes!("../../fonts/notosansjp.ttf"),
            ),
            Font::new(
                "NotoEmoji-Regular",
                include_bytes!("../../fonts/notoemoji.ttf"),
            ),
        ])
    }

    fn lookup(&self, ch: char) -> Result<(usize, GlyphId), String> {
        self.0
            .iter()
            .enumerate()
            .find_map(|(index, font)| font.face.glyph_index(ch).map(|glyph| (index, glyph)))
            .ok_or_else(|| {
                format!(
                    "PDF export cannot render U+{:04X}. Export as text instead.",
                    ch as u32
                )
            })
    }

    pub fn width(&self, ch: char) -> Result<f64, String> {
        let (index, glyph) = self.lookup(ch)?;
        Ok(self.0[index].width(glyph) as f64 / 1000.0)
    }

    pub fn show(&mut self, text: &str, size: f64) -> Result<String, String> {
        let mut out = String::new();
        let mut current = None;
        for ch in text.chars() {
            let (index, _) = self.lookup(ch)?;
            if current != Some(index) {
                if current.is_some() {
                    out.push_str("> Tj ");
                }
                write!(out, "/U{index} {size} Tf <").unwrap();
                current = Some(index);
            }
            let chars = &mut self.0[index].chars;
            let next = chars.len() as u16 + 1;
            let cid = chars.entry(ch).or_insert(next);
            write!(out, "{cid:04X}").unwrap();
        }
        out.push_str("> Tj");
        Ok(out)
    }

    pub fn embed(self, objects: &mut Objects, mut id: usize) -> Result<String, String> {
        let mut resources = String::new();
        for (index, font) in self.0.into_iter().enumerate() {
            if font.chars.is_empty() {
                continue;
            }
            write!(resources, " /U{index} {id} 0 R").unwrap();
            font.embed(objects, id)?;
            id += 6;
        }
        Ok(resources)
    }
}

fn stream(data: &[u8]) -> Vec<u8> {
    let mut bytes = format!("<< /Length {} >>\nstream\n", data.len()).into_bytes();
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(b"\nendstream");
    bytes
}

impl Font {
    fn new(name: &'static str, data: &'static [u8]) -> Self {
        Self {
            face: Face::parse(data, 0).expect("valid bundled font"),
            name,
            data,
            chars: BTreeMap::new(),
        }
    }

    fn width(&self, glyph: GlyphId) -> u32 {
        u32::from(self.face.glyph_hor_advance(glyph).unwrap_or_default()) * 1000
            / u32::from(self.face.units_per_em())
    }

    fn embed(self, objects: &mut Objects, id: usize) -> Result<(), String> {
        let (descendant, descriptor, file, unicode, mapping) =
            (id + 1, id + 2, id + 3, id + 4, id + 5);
        let name = self.name;
        // Assign a CID per character, since different Unicode values can share a glyph.
        let mut glyphs = GlyphRemapper::new();
        let mut gids = vec![0; 2 * (self.chars.len() + 1)];
        let mut widths = String::new();
        let mut cmap = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let chars: Vec<_> = self.chars.iter().collect();
        for chunk in chars.chunks(100) {
            writeln!(cmap, "{} beginbfchar", chunk.len()).unwrap();
            for &(&ch, &cid) in chunk {
                let glyph = self.face.glyph_index(ch).unwrap();
                let offset = 2 * usize::from(cid);
                gids[offset..offset + 2].copy_from_slice(&glyphs.remap(glyph.0).to_be_bytes());
                write!(widths, "{cid} [{}] ", self.width(glyph)).unwrap();
                write!(cmap, "<{cid:04X}> <").unwrap();
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    write!(cmap, "{unit:04X}").unwrap();
                }
                cmap.push_str(">\n");
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend");
        let subset = subsetter::subset(self.data, 0, &glyphs)
            .map_err(|_| format!("Unable to embed {name} in PDF."))?;
        objects.insert(file, stream(&subset));
        objects.insert(unicode, stream(cmap.as_bytes()));
        objects.insert(mapping, stream(&gids));
        objects.insert(id, format!("<< /Type /Font /Subtype /Type0 /BaseFont /JOURNL+{name} /Encoding /Identity-H /DescendantFonts [{descendant} 0 R] /ToUnicode {unicode} 0 R >>").into_bytes());
        objects.insert(descendant, format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /JOURNL+{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {descriptor} 0 R /CIDToGIDMap {mapping} 0 R /W [{widths}] >>").into_bytes());
        objects.insert(descriptor, format!("<< /Type /FontDescriptor /FontName /JOURNL+{name} /Flags 4 /FontBBox [-1000 -500 2000 1500] /ItalicAngle 0 /Ascent 900 /Descent -250 /CapHeight 700 /StemV 80 /FontFile2 {file} 0 R >>").into_bytes());
        Ok(())
    }
}
