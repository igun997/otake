//! A PDF of a document: laid out by `layout`, written here with `pdf-writer`.
//! Fonts are subset to the glyphs a document uses and embedded as CID TrueType
//! fonts with a ToUnicode map, so text stays searchable and copyable. Images
//! are decoded, reduced to a sensible size and embedded with Flate compression.

mod fonts;
mod layout;

use std::collections::{BTreeMap, BTreeSet};

use pdf_writer::types::{CidFontType, FontFlags, SystemInfo};
use pdf_writer::{Content, Filter, Name, Pdf, Rect, Ref, Str, TextStr};
use ttf_parser::GlyphId;

use self::fonts::{Face, Fonts};
use self::layout::{Layout, Op, Page, PAGE_H, PAGE_W};
use super::model::{self as m, Picture};
use crate::{Error, Result};

/// Images wider than this many pixels are reduced before embedding.
const MAX_IMAGE_PX: u32 = 1600;

/// A picture as embedded: its size in pixels and 8-bit RGB.
struct Decoded {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

pub fn render(doc: &m::Document) -> Result<Vec<u8>> {
    let fonts = Fonts::load()?;
    let mut layout = Layout::new(&fonts);
    layout.document(&doc.blocks);
    layout.number_pages();
    let decoded: Vec<Option<Decoded>> = layout.pictures.iter().map(decode).collect();
    write(&doc.title, &fonts, &layout.pages, &decoded)
}

/// One embedded font: its subset, and how the document's characters map onto it.
struct Embedded {
    face: Face,
    /// Character to glyph id in the subset.
    glyph_of: BTreeMap<char, u16>,
    /// Glyph id in the subset to the character it draws (ToUnicode).
    chars: Vec<(u16, char)>,
    widths: Vec<f32>,
    subset: Vec<u8>,
}

fn embed(fonts: &Fonts, face: Face, chars: &BTreeSet<char>) -> Result<Embedded> {
    let mut originals: BTreeMap<char, u16> = BTreeMap::new();
    for ch in chars {
        let gid = fonts.glyph(face, *ch).unwrap_or(0);
        originals.insert(*ch, gid);
    }
    let mut gids: Vec<u16> = originals.values().copied().collect();
    gids.push(0);
    gids.sort_unstable();
    gids.dedup();
    let remapper = subsetter::GlyphRemapper::new_from_glyphs_sorted(&gids);
    let subset = subsetter::subset(face.data(), 0, &remapper)
        .map_err(|e| Error::internal(format!("a font could not be subset: {e:?}")))?;

    let font = fonts.face(face);
    let units = f32::from(font.units_per_em());
    let mut widths = vec![0.0f32; usize::from(remapper.num_gids())];
    for gid in &gids {
        let new = remapper.get(*gid).unwrap_or(0);
        let advance = font.glyph_hor_advance(GlyphId(*gid)).unwrap_or(0);
        widths[usize::from(new)] = f32::from(advance) * 1000.0 / units;
    }
    let glyph_of: BTreeMap<char, u16> = originals
        .iter()
        .map(|(ch, gid)| (*ch, remapper.get(*gid).unwrap_or(0)))
        .collect();
    let chars = glyph_of.iter().map(|(ch, gid)| (*gid, *ch)).collect();
    Ok(Embedded {
        face,
        glyph_of,
        chars,
        widths,
        subset,
    })
}

fn write(
    title: &str,
    fonts: &Fonts,
    pages: &[Page],
    pictures: &[Option<Decoded>],
) -> Result<Vec<u8>> {
    // Which characters each face draws, over the whole document.
    let mut used: BTreeMap<usize, (Face, BTreeSet<char>)> = BTreeMap::new();
    for page in pages {
        for op in &page.ops {
            if let Op::Text { face, text, .. } = op {
                let entry = used
                    .entry(face.index())
                    .or_insert_with(|| (*face, BTreeSet::new()));
                entry.1.extend(text.chars());
            }
        }
    }
    let embedded: Vec<Embedded> = used
        .values()
        .map(|(face, chars)| embed(fonts, *face, chars))
        .collect::<Result<_>>()?;
    let font_of: BTreeMap<usize, usize> = embedded
        .iter()
        .enumerate()
        .map(|(index, font)| (font.face.index(), index))
        .collect();

    let mut ids = Ids::default();
    let catalog_id = ids.next();
    let pages_id = ids.next();
    let info_id = ids.next();
    let font_ids: Vec<[Ref; 5]> = embedded
        .iter()
        .map(|_| [ids.next(), ids.next(), ids.next(), ids.next(), ids.next()])
        .collect();
    let picture_ids: Vec<Ref> = pictures.iter().map(|_| ids.next()).collect();

    let mut pdf = Pdf::new();
    pdf.catalog(catalog_id).pages(pages_id);
    {
        let mut info = pdf.document_info(info_id);
        info.title(TextStr(title));
        info.creator(TextStr("Otake"));
        info.producer(TextStr("Otake"));
    }

    for (index, font) in embedded.iter().enumerate() {
        write_font(&mut pdf, fonts, font, font_ids[index]);
    }
    for (index, picture) in pictures.iter().enumerate() {
        if let Some(picture) = picture {
            let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&picture.rgb, 6);
            let mut image = pdf.image_xobject(picture_ids[index], &compressed);
            image
                .width(picture.width as i32)
                .height(picture.height as i32)
                .bits_per_component(8)
                .filter(Filter::FlateDecode);
            image.color_space().device_rgb();
        }
    }

    let mut page_ids = Vec::with_capacity(pages.len());
    for page in pages {
        let page_id = ids.next();
        let content_id = ids.next();
        let (content, links) = content_of(page, &font_of, &embedded, pictures);
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&content, 6);
        pdf.stream(content_id, &compressed)
            .filter(Filter::FlateDecode);

        let mut annotations = Vec::new();
        for (x, y, w, h, url) in links {
            let annotation_id = ids.next();
            let mut annotation = pdf.annotation(annotation_id);
            annotation
                .subtype(pdf_writer::types::AnnotationType::Link)
                .rect(Rect::new(x, PAGE_H - y - h, x + w, PAGE_H - y));
            annotation.border(0.0, 0.0, 0.0, None);
            annotation
                .action()
                .action_type(pdf_writer::types::ActionType::Uri)
                .uri(Str(url.as_bytes()));
            annotations.push(annotation_id);
        }

        let mut written = pdf.page(page_id);
        written
            .parent(pages_id)
            .media_box(Rect::new(0.0, 0.0, PAGE_W, PAGE_H))
            .contents(content_id);
        if !annotations.is_empty() {
            written.annotations(annotations);
        }
        {
            let mut resources = written.resources();
            {
                let mut fonts_dict = resources.fonts();
                for font in &embedded {
                    let name = font_name(font.face);
                    fonts_dict.pair(
                        Name(name.as_bytes()),
                        font_ids[font_of[&font.face.index()]][0],
                    );
                }
            }
            let mut xobjects = resources.x_objects();
            for (index, picture) in pictures.iter().enumerate() {
                if picture.is_some() {
                    let name = picture_name(index);
                    xobjects.pair(Name(name.as_bytes()), picture_ids[index]);
                }
            }
        }
        page_ids.push(page_id);
    }
    pdf.pages(pages_id)
        .kids(page_ids.iter().copied())
        .count(page_ids.len() as i32);

    Ok(pdf.finish())
}

#[derive(Default)]
struct Ids(i32);

impl Ids {
    fn next(&mut self) -> Ref {
        self.0 += 1;
        Ref::new(self.0)
    }
}

fn font_name(face: Face) -> String {
    format!("F{}", face.index())
}

fn picture_name(index: usize) -> String {
    format!("Im{index}")
}

/// Writes a face as a CID font: the font file, its descriptor, widths, and ToUnicode.
/// `ids` holds the font, the CID font, the descriptor, the file and the ToUnicode map.
fn write_font(pdf: &mut Pdf, fonts: &Fonts, font: &Embedded, ids: [Ref; 5]) {
    let [type0, cid, descriptor, file, to_unicode] = ids;
    let name = font.face.base_font();
    let face = fonts.face(font.face);
    let units = f32::from(face.units_per_em());
    let scale = |value: f32| value * 1000.0 / units;

    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&font.subset, 6);
    pdf.stream(file, &compressed).filter(Filter::FlateDecode);

    let bbox = face.global_bounding_box();
    let mut flags = FontFlags::NON_SYMBOLIC;
    if font.face.is_italic() {
        flags |= FontFlags::ITALIC;
    }
    if font.face.is_mono() {
        flags |= FontFlags::FIXED_PITCH;
    }
    {
        let mut desc = pdf.font_descriptor(descriptor);
        desc.name(Name(name.as_bytes()))
            .flags(flags)
            .bbox(Rect::new(
                scale(f32::from(bbox.x_min)),
                scale(f32::from(bbox.y_min)),
                scale(f32::from(bbox.x_max)),
                scale(f32::from(bbox.y_max)),
            ))
            .italic_angle(face.italic_angle())
            .ascent(scale(f32::from(face.ascender())))
            .descent(scale(f32::from(face.descender())))
            .cap_height(scale(f32::from(
                face.capital_height().unwrap_or(face.ascender()),
            )))
            .stem_v(80.0)
            .font_file2(file);
    }
    {
        let mut cid_font = pdf.cid_font(cid);
        cid_font
            .subtype(CidFontType::Type2)
            .base_font(Name(name.as_bytes()))
            .system_info(SystemInfo {
                registry: Str(b"Adobe"),
                ordering: Str(b"Identity"),
                supplement: 0,
            })
            .font_descriptor(descriptor)
            .cid_to_gid_map_predefined(Name(b"Identity"));
        cid_font
            .widths()
            .consecutive(0, font.widths.iter().copied());
    }
    {
        let mut type0_font = pdf.type0_font(type0);
        type0_font
            .base_font(Name(name.as_bytes()))
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid)
            .to_unicode(to_unicode);
    }
    let map = to_unicode_map(&font.chars);
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&map, 6);
    pdf.stream(to_unicode, &compressed)
        .filter(Filter::FlateDecode);
}

/// The ToUnicode CMap: glyph id to the character it draws, so copy and search work.
fn to_unicode_map(chars: &[(u16, char)]) -> Vec<u8> {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for block in chars.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", block.len()));
        for (gid, ch) in block {
            let mut units = [0u16; 2];
            let encoded: String = ch
                .encode_utf16(&mut units)
                .iter()
                .map(|unit| format!("{unit:04X}"))
                .collect();
            out.push_str(&format!("<{gid:04X}> <{encoded}>\n"));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap CMapName currentdict /CMap defineresource pop end end\n");
    out.into_bytes()
}

/// A link on a page: its box (x, y, width, height) from the top, and its target.
type Link = (f32, f32, f32, f32, String);

/// The content stream of a page, and the links it holds.
fn content_of(
    page: &Page,
    font_of: &BTreeMap<usize, usize>,
    embedded: &[Embedded],
    pictures: &[Option<Decoded>],
) -> (Vec<u8>, Vec<Link>) {
    let mut content = Content::new();
    let mut links = Vec::new();
    for op in &page.ops {
        match op {
            Op::Text {
                x,
                y,
                face,
                size,
                color,
                text,
            } => {
                let font = &embedded[font_of[&face.index()]];
                let mut bytes = Vec::with_capacity(text.len() * 2);
                for ch in text.chars() {
                    let gid = font.glyph_of.get(&ch).copied().unwrap_or(0);
                    bytes.extend_from_slice(&gid.to_be_bytes());
                }
                let name = font_name(*face);
                let (r, g, b) = rgb(*color);
                content
                    .begin_text()
                    .set_font(Name(name.as_bytes()), *size)
                    .set_fill_rgb(r, g, b)
                    .set_text_matrix([1.0, 0.0, 0.0, 1.0, *x, PAGE_H - y])
                    .show(Str(&bytes))
                    .end_text();
            }
            Op::Rect {
                x,
                y,
                w,
                h,
                fill,
                stroke,
            } => {
                let bottom = PAGE_H - y - h;
                if let Some(color) = fill {
                    let (r, g, b) = rgb(*color);
                    content
                        .save_state()
                        .set_fill_rgb(r, g, b)
                        .rect(*x, bottom, *w, *h)
                        .fill_nonzero()
                        .restore_state();
                }
                if let Some(color) = stroke {
                    let (r, g, b) = rgb(*color);
                    content
                        .save_state()
                        .set_stroke_rgb(r, g, b)
                        .set_line_width(0.5)
                        .rect(*x, bottom, *w, *h)
                        .stroke()
                        .restore_state();
                }
            }
            Op::Line {
                x1,
                y1,
                x2,
                y2,
                width,
                color,
            } => {
                let (r, g, b) = rgb(*color);
                content
                    .save_state()
                    .set_stroke_rgb(r, g, b)
                    .set_line_width(*width)
                    .move_to(*x1, PAGE_H - y1)
                    .line_to(*x2, PAGE_H - y2)
                    .stroke()
                    .restore_state();
            }
            Op::Image {
                x,
                y,
                w,
                h,
                picture,
            } => {
                // Pictures that could not be decoded are not in the file: nothing is drawn.
                if pictures[*picture].is_some() {
                    let name = picture_name(*picture);
                    content
                        .save_state()
                        .transform([*w, 0.0, 0.0, *h, *x, PAGE_H - y - h])
                        .x_object(Name(name.as_bytes()))
                        .restore_state();
                }
            }
            Op::Link { x, y, w, h, url } => links.push((*x, *y, *w, *h, url.clone())),
        }
    }
    (content.finish().into_vec(), links)
}

fn rgb(color: u32) -> (f32, f32, f32) {
    let part = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    (part(16), part(8), part(0))
}

/// The picture as 8-bit RGB over white, reduced when it is large. `None` when it cannot be decoded.
fn decode(picture: &Picture) -> Option<Decoded> {
    let mut image = image::load_from_memory(&picture.bytes).ok()?.to_rgba8();
    let (mut width, mut height) = image.dimensions();
    if width.max(height) > MAX_IMAGE_PX {
        let scale = f64::from(MAX_IMAGE_PX) / f64::from(width.max(height));
        width = ((f64::from(width) * scale).round() as u32).max(1);
        height = ((f64::from(height) * scale).round() as u32).max(1);
        image =
            image::imageops::resize(&image, width, height, image::imageops::FilterType::Triangle);
    }
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for pixel in image.pixels() {
        let alpha = f32::from(pixel[3]) / 255.0;
        for channel in &pixel.0[..3] {
            let value = f32::from(*channel) * alpha + 255.0 * (1.0 - alpha);
            rgb.push(value.round() as u8);
        }
    }
    Some(Decoded { width, height, rgb })
}
