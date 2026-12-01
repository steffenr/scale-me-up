use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage};
use parking_lot::Mutex as PlMutex;
use scalemeup_core::{Rect, MAX_OUTPUT_PIXELS, MAX_OUTPUT_SIDE};

use crate::model::{now_ms, Project, ResultRecord, Source};

pub const MAX_INPUT_PIXELS: u64 = 120_000_000;
pub const MAX_INPUT_SIDE: u32 = 16_384;

pub struct Store {
    root: PathBuf,
    write_lock: PlMutex<()>,
    _process_lock: Mutex<()>,
}

impl Store {
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(root.join("projects"))?;
        fs::create_dir_all(root.join("cache"))?;
        fs::create_dir_all(root.join("tmp"))?;
        Ok(Self {
            root,
            write_lock: PlMutex::new(()),
            _process_lock: Mutex::new(()),
        })
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    fn project_dir(&self, id: &str) -> Result<PathBuf> {
        if uuid::Uuid::parse_str(id).is_err() {
            bail!("invalid project id");
        }
        Ok(self.projects_dir().join(id))
    }

    pub fn source_path(&self, id: &str) -> Result<PathBuf> {
        Ok(self.project_dir(id)?.join("source.png"))
    }

    pub fn thumb_path(&self, id: &str) -> Result<PathBuf> {
        Ok(self.project_dir(id)?.join("thumb.jpg"))
    }

    pub fn result_path(&self, id: &str, result_id: &str, ext: &str) -> Result<PathBuf> {
        if uuid::Uuid::parse_str(result_id).is_err() {
            bail!("invalid result id");
        }
        Ok(self
            .project_dir(id)?
            .join("results")
            .join(format!("{result_id}.{ext}")))
    }

    pub fn create_project(&self, bytes: &[u8], filename: &str) -> Result<Project> {
        let decoded = image::load_from_memory(bytes).context("could not decode image")?;
        let (width, height) = (decoded.width(), decoded.height());
        if width == 0 || height == 0 {
            bail!("image is empty");
        }
        if width > MAX_INPUT_SIDE || height > MAX_INPUT_SIDE {
            bail!(
                "input is too large ({width} × {height}); the maximum edge is {MAX_INPUT_SIDE}px"
            );
        }
        if u64::from(width) * u64::from(height) > MAX_INPUT_PIXELS {
            bail!("input is too large ({width} × {height}); the maximum is 120 MP");
        }
        let rgb = flatten_to_rgb(decoded);

        let id = uuid::Uuid::new_v4().simple().to_string();
        let dir = self.project_dir(&id)?;
        fs::create_dir_all(dir.join("results"))?;
        save_png(&rgb, &dir.join("source.png"))?;

        let thumb = fit(&rgb, 720);
        save_jpeg(&thumb, &dir.join("thumb.jpg"), 86)?;

        let hash = hash_image(&rgb);
        let stem = Path::new(filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled");
        let name: String = stem.chars().take(120).collect();

        let project = Project {
            id: id.clone(),
            name,
            created_at: now_ms(),
            source: Source {
                width,
                height,
                hash,
                filename: filename.chars().take(240).collect(),
            },
            layers: Vec::new(),
            results: Vec::new(),
        };
        self.save_project(&project)?;
        Ok(project)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.projects_dir())? {
            let Ok(entry) = entry else { continue };
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if uuid::Uuid::parse_str(&id).is_err() {
                continue;
            }
            if let Ok(project) = self.load_project(&id) {
                out.push(project);
            }
        }
        out.sort_by_key(|p| std::cmp::Reverse(p.created_at));
        out.truncate(50);
        Ok(out)
    }

    pub fn load_project(&self, id: &str) -> Result<Project> {
        let path = self.project_dir(id)?.join("project.json");
        let data = fs::read(&path).with_context(|| format!("project {id} not found"))?;
        let project: Project =
            serde_json::from_slice(&data).context("project metadata is corrupt")?;
        Ok(project)
    }

    pub fn save_project(&self, project: &Project) -> Result<()> {
        let dir = self.project_dir(&project.id)?;
        fs::create_dir_all(dir.join("results"))?;
        let path = dir.join("project.json");
        let tmp = dir.join("project.json.tmp");
        let data = serde_json::to_vec_pretty(project)?;
        fs::write(&tmp, data)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn update_project<F>(&self, id: &str, f: F) -> Result<Project>
    where
        F: FnOnce(&mut Project) -> Result<()>,
    {
        let _guard = self.write_lock.lock();
        let mut project = self.load_project(id)?;
        f(&mut project)?;
        self.save_project(&project)?;
        Ok(project)
    }

    pub fn delete_project(&self, id: &str) -> Result<()> {
        let dir = self.project_dir(id)?;
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn add_result(&self, id: &str, image: &RgbImage, record: ResultRecord) -> Result<Project> {
        let dir = self.project_dir(id)?.join("results");
        fs::create_dir_all(&dir)?;
        save_png(image, &dir.join(format!("{}.png", record.id)))?;
        save_jpeg(
            &fit(image, 2560),
            &dir.join(format!("{}.preview.jpg", record.id)),
            90,
        )?;
        save_jpeg(
            &fit(image, 640),
            &dir.join(format!("{}.thumb.jpg", record.id)),
            84,
        )?;

        self.update_project(id, |project| {
            project.results.push(record);
            while project.results.len() > 80 {
                let old = project.results.remove(0);
                let _ = fs::remove_file(dir.join(format!("{}.png", old.id)));
                let _ = fs::remove_file(dir.join(format!("{}.preview.jpg", old.id)));
                let _ = fs::remove_file(dir.join(format!("{}.thumb.jpg", old.id)));
            }
            Ok(())
        })
    }

    pub fn cache_path(&self, key: &str) -> PathBuf {
        self.root.join("cache").join(format!("{key}.png"))
    }

    pub fn cache_get(&self, key: &str) -> Option<PathBuf> {
        let path = self.cache_path(key);
        path.is_file().then_some(path)
    }

    pub fn cache_store(&self, key: &str, source: &Path) -> Result<PathBuf> {
        let path = self.cache_path(key);
        if path.is_file() {
            return Ok(path);
        }
        let tmp = self
            .root
            .join("tmp")
            .join(format!("cache-{}.png", uuid::Uuid::new_v4().simple()));
        fs::copy(source, &tmp).context("could not copy result into cache")?;
        fs::rename(&tmp, &path).context("could not commit cache entry")?;
        Ok(path)
    }

    pub fn temp_png(&self) -> Result<TempPath> {
        let path = self
            .root
            .join("tmp")
            .join(format!("{}.png", uuid::Uuid::new_v4().simple()));
        Ok(TempPath { path })
    }
}

pub struct TempPath {
    pub path: PathBuf,
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn hash_image(image: &RgbImage) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&image.width().to_le_bytes());
    hasher.update(&image.height().to_le_bytes());
    hasher.update(image.as_raw());
    hasher.finalize().to_hex().to_string()
}

pub fn flatten_to_rgb(image: image::DynamicImage) -> RgbImage {
    let rgba = image.to_rgba8();
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
        let a = f32::from(src[3]) / 255.0;
        let blend = |c: u8| -> u8 {
            if a >= 1.0 {
                c
            } else {
                (f32::from(c) * a + 255.0 * (1.0 - a))
                    .round()
                    .clamp(0.0, 255.0) as u8
            }
        };
        *dst = Rgb([blend(src[0]), blend(src[1]), blend(src[2])]);
    }
    rgb
}

pub fn load_rgb(path: &Path) -> Result<RgbImage> {
    let image = image::ImageReader::open(path)?
        .with_guessed_format()
        .context("could not determine image format")?
        .decode()
        .with_context(|| format!("could not decode {}", path.display()))?;
    Ok(flatten_to_rgb(image))
}

pub fn save_png(image: &RgbImage, path: &Path) -> Result<()> {
    let file = BufWriter::new(File::create(path)?);
    let encoder = PngEncoder::new_with_quality(file, CompressionType::Fast, FilterType::Adaptive);
    encoder.write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        ExtendedColorType::Rgb8,
    )?;
    Ok(())
}

pub fn save_jpeg(image: &RgbImage, path: &Path, quality: u8) -> Result<()> {
    let file = BufWriter::new(File::create(path)?);
    let mut writer = BufWriter::new(file);
    JpegEncoder::new_with_quality(&mut writer, quality)
        .encode_image(image)
        .context("could not encode jpeg")?;
    writer.flush()?;
    Ok(())
}

pub fn fit(image: &RgbImage, max_side: u32) -> RgbImage {
    let longest = image.width().max(image.height());
    if longest <= max_side {
        return image.clone();
    }
    let ratio = f64::from(max_side) / f64::from(longest);
    let w = (f64::from(image.width()) * ratio).round().max(1.0) as u32;
    let h = (f64::from(image.height()) * ratio).round().max(1.0) as u32;
    image::imageops::thumbnail(image, w, h)
}

pub fn validate_output(rect: Rect, scale: u8) -> Result<()> {
    let size = rect.scaled(scale).size();
    if size.is_empty() {
        bail!("the output would be empty");
    }
    if size.width > MAX_OUTPUT_SIDE || size.height > MAX_OUTPUT_SIDE {
        bail!(
            "the output would be {} × {} px; the maximum edge is {}px",
            size.width,
            size.height,
            MAX_OUTPUT_SIDE
        );
    }
    if size.pixels() > MAX_OUTPUT_PIXELS {
        bail!(
            "the output would be {:.1} MP; the maximum is {} MP",
            size.pixels() as f64 / 1_000_000.0,
            MAX_OUTPUT_PIXELS / 1_000_000
        );
    }
    Ok(())
}
