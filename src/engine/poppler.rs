//! The Linux PDF engine uses Poppler's command-line tools for page metadata and clipped rasterization.

use std::cell::RefCell;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use eframe::egui::{Vec2, vec2};

use crate::layout::{Rotation, Rotations};
use crate::renderer::{Link, OutlineEntry};
use crate::text_boxes::{Highlight, TextBox};

pub fn autoreleasepool<R>(f: impl FnOnce() -> R) -> R {
    f()
}

pub struct Document {
    // Poppler reopens this descriptor by path on each draw. Keeping it open preserves the
    // originally opened file if the document is moved or replaced.
    file: File,
    pages: Vec<PageGeometry>,
    rotations: Rotations,
}

struct PageGeometry {
    size: Vec2,
    rotation: i32,
}

pub struct Page<'a> {
    doc: &'a Document,
    index: u32,
    geometry: &'a PageGeometry,
    rotation: Rotation,
}

impl Document {
    pub fn open(path: &Path, rotations: &Rotations) -> Result<Self, String> {
        let failed = || format!("Could not open {}", path.display());
        if !path.metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(failed());
        }
        let file = File::open(path).map_err(|_| failed())?;
        // An end page above the actual count is clamped. The explicit range also makes
        // pdfinfo number its per-page fields for single-page documents.
        let info = Command::new("pdfinfo")
            .env("LC_ALL", "C")
            .args(["-f", "1", "-l", "2147483647", "/proc/self/fd/0"])
            .stdin(file.try_clone().map_err(|_| failed())?)
            .output()
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => "PDF viewing requires Poppler's pdfinfo and pdftoppm tools".to_string(),
                _ => failed(),
            })?;
        if !info.status.success() {
            return Err(failed());
        }
        let pages = page_geometry(&String::from_utf8_lossy(&info.stdout)).ok_or_else(failed)?;
        Ok(Self { file, pages, rotations: rotations.clone() })
    }

    pub fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    pub fn page(&self, index: u32) -> Option<Page<'_>> {
        Some(Page { doc: self, index, geometry: self.pages.get(index as usize)?, rotation: self.rotations.of(index) })
    }

    pub fn outline(&self) -> Vec<OutlineEntry> {
        Vec::new()
    }
}

fn page_geometry(info: &str) -> Option<Vec<PageGeometry>> {
    let (_, info) = info.rsplit_once("\nPages:")?;
    let mut lines = info.lines();
    let count: usize = lines.next()?.trim().parse().ok()?;
    let mut pages = Vec::<PageGeometry>::new();
    for line in lines {
        let mut fields = line.split_ascii_whitespace();
        if fields.next() != Some("Page") {
            continue;
        }
        let field = fields.next()?;
        let (index, label) = match field {
            "size:" | "rot:" if count == 1 => (1, field),
            _ => (field.parse::<usize>().ok()?, fields.next()?),
        };
        match label {
            "size:" if index == pages.len() + 1 => {
                let width: f32 = fields.next()?.parse().ok()?;
                if fields.next()? != "x" {
                    return None;
                }
                let height: f32 = fields.next()?.parse().ok()?;
                if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
                    return None;
                }
                pages.push(PageGeometry { size: vec2(width, height), rotation: 0 });
            }
            "rot:" if index == pages.len() => {
                pages.last_mut()?.rotation = fields.next()?.parse::<i32>().ok()?.rem_euclid(360);
            }
            _ => {}
        }
    }
    (count > 0 && count == pages.len()).then_some(pages)
}

impl Page<'_> {
    pub fn size(&self) -> Vec2 {
        let size = self.geometry.size;
        if swaps_axes(self.geometry.rotation + self.rotation.degrees()) { vec2(size.y, size.x) } else { size }
    }

    pub fn links(&self) -> Vec<Link> {
        Vec::new()
    }

    pub fn text_boxes(&self) -> Vec<TextBox> {
        Vec::new()
    }

    pub fn highlights(&self) -> Vec<Highlight> {
        Vec::new()
    }
}

fn swaps_axes(degrees: i32) -> bool {
    degrees.rem_euclid(180) == 90
}

pub struct Bitmap<'a> {
    rgba: RefCell<&'a mut [u8]>,
    width: usize,
    height: usize,
}

impl<'a> Bitmap<'a> {
    pub fn new(rgba: &'a mut [u8], width: u32, height: u32) -> Option<Self> {
        let (width, height) = (width as usize, height as usize);
        (width.checked_mul(height)?.checked_mul(4)? == rgba.len()).then_some(Self {
            rgba: RefCell::new(rgba),
            width,
            height,
        })
    }

    pub fn draw(&self, page: &Page, page_px: [f64; 2], top_left: [f64; 2]) -> Option<()> {
        let [w, h] = page_px.map(|v| v.round() as i64);
        let [ox, oy] = top_left.map(|v| v.round() as i64);
        let x = 0.max(-ox);
        let y = 0.max(-oy);
        let right = w.min(self.width as i64 - ox);
        let bottom = h.min(self.height as i64 - oy);
        if x >= right || y >= bottom {
            return Some(());
        }

        let rotation = page.rotation.degrees();
        // pdftoppm applies the PDF's intrinsic rotation. Undo the user's turn on the
        // requested clip before asking Poppler to rasterize it.
        let [left, top, columns, rows] = match rotation {
            90 => [y, w - right, bottom - y, right - x],
            180 => [w - right, h - bottom, right - x, bottom - y],
            270 => [h - bottom, x, bottom - y, right - x],
            _ => [x, y, right - x, bottom - y],
        };
        let [sx, sy] = if swaps_axes(page.geometry.rotation + rotation) { [h, w] } else { [w, h] };
        let number = (page.index + 1).to_string();
        let mut child = Command::new("pdftoppm")
            .args(["-f", &number, "-l", &number, "-singlefile", "-cropbox"])
            .args(["-scale-to-x", &sx.to_string(), "-scale-to-y", &sy.to_string()])
            .args([
                "-x",
                &left.to_string(),
                "-y",
                &top.to_string(),
                "-W",
                &columns.to_string(),
                "-H",
                &rows.to_string(),
            ])
            .arg("/proc/self/fd/0")
            .stdin(page.doc.file.try_clone().ok()?)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let read = child.stdout.take().and_then(|mut ppm| {
            self.read_ppm(&mut ppm, [columns as usize, rows as usize], [(x + ox) as usize, (y + oy) as usize], rotation)
        });
        if read.is_none() {
            let _ = child.kill();
        }
        let status = child.wait().ok()?;
        status.success().then_some(())?;
        read
    }

    fn read_ppm(
        &self,
        ppm: &mut impl Read,
        [columns, rows]: [usize; 2],
        [x, y]: [usize; 2],
        rotation: i32,
    ) -> Option<()> {
        // pdftoppm emits this header before the packed RGB bytes.
        let expected = format!("P6\n{columns} {rows}\n255\n");
        let mut rgb = [0; 4096 * 3];
        let header = &mut rgb[..expected.len()];
        ppm.read_exact(header).ok()?;
        if header != expected.as_bytes() {
            return None;
        }

        let mut rgba = self.rgba.borrow_mut();
        for sy in 0..rows {
            for start in (0..columns).step_by(rgb.len() / 3) {
                let count = (columns - start).min(rgb.len() / 3);
                let chunk = &mut rgb[..count * 3];
                ppm.read_exact(chunk).ok()?;
                for (offset, pixel) in chunk.as_chunks::<3>().0.iter().enumerate() {
                    let sx = start + offset;
                    let (u, v) = match rotation {
                        90 => (rows - 1 - sy, sx),
                        180 => (columns - 1 - sx, rows - 1 - sy),
                        270 => (sy, columns - 1 - sx),
                        _ => (sx, sy),
                    };
                    let dest = ((y + v) * self.width + x + u) * 4;
                    rgba[dest..dest + 4].copy_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
                }
            }
        }
        // Verify EOF without reading unbounded data if Poppler emits extra bytes.
        (ppm.read(&mut rgb[..1]).ok()? == 0).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Stream, dictionary};

    #[test]
    fn streams_ppm_pixels_in_order_at_each_rotation() {
        let mut ppm = b"P6\n3 2\n255\n".to_vec();
        for red in 1..=6 {
            ppm.extend_from_slice(&[red, 10, 20]);
        }

        for (rotation, width, height, expected) in [
            (0, 3, 2, [1, 2, 3, 4, 5, 6]),
            (90, 2, 3, [4, 1, 5, 2, 6, 3]),
            (180, 3, 2, [6, 5, 4, 3, 2, 1]),
            (270, 2, 3, [3, 6, 2, 5, 1, 4]),
        ] {
            let mut rgba = [0; 24];
            Bitmap::new(&mut rgba, width, height)
                .unwrap()
                .read_ppm(&mut ppm.as_slice(), [3, 2], [0, 0], rotation)
                .unwrap();
            assert_eq!(*rgba.as_chunks::<4>().0, expected.map(|r| [r, 10, 20, 255]));
        }
    }

    #[test]
    fn renders_cropped_pages_with_intrinsic_and_user_rotation() {
        let mut pdf = lopdf::Document::with_version("1.4");
        let pages = pdf.new_object_id();
        let content = pdf.add_object(Stream::new(dictionary! {}, b"1 0 0 rg 50 60 30 40 re f\n".to_vec()));
        let first = pdf.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages,
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
            "CropBox" => vec![50.into(), 60.into(), 150.into(), 260.into()],
            "Rotate" => 90, "Resources" => dictionary! {}, "Contents" => content,
        });
        let second = pdf.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages,
            "MediaBox" => vec![0.into(), 0.into(), 120.into(), 180.into()],
        });
        pdf.set_object(
            pages,
            dictionary! { "Type" => "Pages", "Count" => 2, "Kids" => vec![first.into(), second.into()] },
        );
        let catalog = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        pdf.trailer.set("Root", catalog);
        let path = std::env::temp_dir().join(format!("lightweight-pdf-poppler-{}.pdf", std::process::id()));
        pdf.save(&path).unwrap();

        let mut rotations = Rotations::default();
        let docs: Vec<_> = (0..4)
            .map(|_| {
                let doc = Document::open(&path, &rotations).unwrap();
                rotations.turn_page(0, true);
                doc
            })
            .collect();
        std::fs::remove_file(path).unwrap();

        for (doc, (w, h, x, y)) in
            docs.iter().zip([(200, 100, 10, 10), (100, 200, 90, 10), (200, 100, 190, 90), (100, 200, 10, 190)])
        {
            assert_eq!(doc.page_count(), 2);
            assert_eq!(doc.page(1).unwrap().size(), vec2(120.0, 180.0));
            assert!(doc.page(2).is_none());

            let page = doc.page(0).unwrap();
            assert_eq!(page.size(), vec2(w as f32, h as f32));
            let mut rgba = [0; 3 * 2 * 4];
            Bitmap::new(&mut rgba, 3, 2)
                .unwrap()
                .draw(&page, [w as f64, h as f64], [-(x as f64), -(y as f64)])
                .unwrap();
            assert!(rgba.as_chunks::<4>().0.iter().all(|&p| p == [255, 0, 0, 255]));

            let mut rgba = [0; 3 * 2 * 4];
            Bitmap::new(&mut rgba, 3, 2).unwrap().draw(&page, [w as f64, h as f64], [2.0, 1.0]).unwrap();
            assert_eq!(&rgba[..20], &[0; 20]);
            assert_eq!(&rgba[20..], if x == 10 && y == 10 { &[255, 0, 0, 255] } else { &[255; 4] });
        }
    }
}
