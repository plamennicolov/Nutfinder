//! The search models in ONNX Runtime: on the graphics card through Direct3D 12, or else on the processor. Each gives vectors
//! of length 1 for texts and pictures.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use image::RgbImage;
use ort::environment::Environment;
use ort::memory::DeviceType;
use ort::session::{Session, SessionInputValue};
use ort::value::Tensor;
use tokenizers::{EncodeOptions, Tokenizer};

use crate::picture::{self, IMAGE_TOKENS, PATCH, POOL};

const WEBGPU: &str = "WebGpuExecutionProvider";
/// What EmbeddingGemma 2 expects before a search
const QUERY: &str = "task: search result | query: ";
/// Numbers of its special tokens
const START: i64 = 2;
const END: i64 = 1;
const PAD: i64 = 0;
const IMAGE_START: i64 = 255_999;
const IMAGE: i64 = 258_880;
const IMAGE_END: i64 = 258_882;
/// Numbers per token inside it
const WIDTH: usize = 512;

/// Why something did not work. The app shows it as a detail
pub struct Failure(pub String);

impl<E: std::fmt::Display> From<E> for Failure {
    fn from(e: E) -> Self {
        Self(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// EmbeddingGemma 2: pictures become tokens in a text
    Gemma,
    /// Mistral Multimodal Embed: one part for texts, and one for pictures of any proportions
    Mistral,
}

pub struct Model {
    kind: Kind,
    tokens: Tokenizer,
    text: Mutex<Session>,
    vision: Mutex<Session>,
    /// A graphics card does one thing after the other. The processor can search while it reads pictures
    card: Option<Mutex<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A file that belongs to this program. In the app it is next to it
fn beside(name: &str) -> Result<PathBuf> {
    let folder = match std::env::var_os("NUTFINDER_ONNXRUNTIME") {
        Some(folder) => PathBuf::from(folder),
        None => std::env::current_exe()?.parent().unwrap_or(Path::new("")).into(),
    };
    Ok(folder.join(name))
}

/// The vectors in an answer of a model
fn rows(session: &mut Session, inputs: Vec<(&str, SessionInputValue)>, output: Option<&str>) -> Result<Vec<Vec<f32>>> {
    let out = session.run(inputs)?;
    let value = match output {
        Some(name) => out.get(name).ok_or("the model gives no such answer")?,
        None => &out[0],
    };
    let (shape, data) = value.try_extract_tensor::<f32>()?;
    let width = usize::try_from(*shape.last().ok_or("the model gave a single number")?)?;
    Ok(data.chunks(width.max(1)).map(<[f32]>::to_vec).collect())
}

/// Rows of token numbers in one table, and which places in it are used
fn table(rows: &[Vec<i64>], pad: i64) -> Result<[Tensor<i64>; 2]> {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let fill = |value: &dyn Fn(&[i64], usize) -> i64| {
        Tensor::from_array(([rows.len(), width], rows.iter().flat_map(|row| (0..width).map(|n| value(row, n))).collect::<Vec<_>>()))
    };
    Ok([fill(&|row, n| row.get(n).copied().unwrap_or(pad))?, fill(&|row, n| (n < row.len()).into())?])
}

impl Model {
    /// Load a model and try it. That is also its slow first run
    pub fn open(folder: &Path, on_card: bool) -> Result<Self> {
        let library = if cfg!(windows) { "onnxruntime.dll" } else { "libonnxruntime.so" };
        let engine = ort::init_from(beside(library)?)?.with_telemetry(false).build()?;
        if on_card {
            engine.register_ep_library("webgpu", beside("onnxruntime_providers_webgpu.dll")?)?;
        }
        let parts = folder.join("onnx");
        let (kind, text, vision) = if parts.join("model_fp16.onnx").is_file() {
            (Kind::Gemma, "model_fp16.onnx", "vision_encoder_fp16.onnx")
        } else {
            (Kind::Mistral, "text_encoder_int8.onnx", "vision_encoder_int8.onnx")
        };
        let session = |name| Self::session(&engine, &parts.join(name), on_card).map(Mutex::new);
        let model = Self {
            kind, text: session(text)?, vision: session(vision)?, card: on_card.then(Mutex::default),
            tokens: tokenizers::from_file(folder.join("tokenizer.json"))?,
        };
        let mut vectors = model.names(&["wheel".to_string()])?;
        vectors.extend(model.images(&vec![RgbImage::from_pixel(768, 768, [255; 3].into()); model.batch()])?);
        // A problem of the driver can show as numbers that make no sense
        let is_fine = |v: &Vec<f32>| (v.iter().map(|x| x * x).sum::<f32>().sqrt() - 1.0).abs() < 0.01;
        if vectors.iter().all(is_fine) { Ok(model) } else { Err("the results are not usable".into()) }
    }

    fn session(engine: &Environment, path: &Path, on_card: bool) -> Result<Session> {
        let mut builder = Session::builder(engine)?;
        if on_card {
            let card = engine.devices().find(|d| d.ep().is_ok_and(|name| name == WEBGPU) && d.hardware_device().ty() == DeviceType::GPU)
                .ok_or("no graphics card that can be used")?;
            builder = builder.with_devices([card], Some(&[("powerPreference".into(), "high-performance".into())]))?;
        }
        Ok(builder.commit_from_file(path)?)
    }

    /// Pictures to look at together. On the processor one by one, so that stopping does not take long. Of Mistral, 8 are
    /// hardly faster but take over 7 GB of the graphics card
    pub fn batch(&self) -> usize {
        if self.card.is_some() && self.kind == Kind::Gemma { 8 } else { 1 }
    }

    pub fn query(&self, text: &str) -> Result<Vec<f32>> {
        let text = if self.kind == Kind::Gemma { format!("{QUERY}{text}") } else { text.into() };
        Ok(self.names(&[text])?.remove(0))
    }

    pub fn names(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        // A name that looks like a special token of EmbeddingGemma is still only a name
        let mut options = EncodeOptions::default();
        options.encode_special_tokens = self.kind == Kind::Gemma;
        let found = self.tokens.encode(texts.to_vec(), &options).wait()?;
        self.read(&found.iter().map(|e| e.ids().iter().copied().map(i64::from).collect()).collect::<Vec<_>>(), &[])
    }

    /// Vectors for rows of tokens. `pictures`: the tokens of pictures that belong in them, for EmbeddingGemma
    fn read(&self, tokens: &[Vec<i64>], pictures: &[Vec<f32>]) -> Result<Vec<Vec<f32>>> {
        let [ids, used] = table(tokens, PAD)?;
        let mut inputs = vec![("input_ids", ids.into()), ("attention_mask", used.into())];
        if self.kind == Kind::Gemma {
            let features = |rows: &[Vec<f32>]| Tensor::from_array(([rows.len(), WIDTH], rows.concat()));
            inputs.push(("image_features", features(pictures)?.into()));
            inputs.push(("video_features", features(&[])?.into()));
            inputs.push(("audio_features", features(&[])?.into()));
        }
        let _card = self.card.as_ref().map(lock);
        rows(&mut lock(&self.text), inputs, Some(if self.kind == Kind::Gemma { "sentence_embedding" } else { "text_embeds" }))
    }

    pub fn pictures(&self, paths: &[PathBuf]) -> Result<Vec<Vec<f32>>> {
        self.images(&paths.iter().map(|path| picture::open(path)).collect::<Result<Vec<_>>>()?)
    }

    fn images(&self, images: &[RgbImage]) -> Result<Vec<Vec<f32>>> {
        if self.kind == Kind::Mistral {
            return images.iter().map(|image| {
                let (shape, pixels) = picture::normalized(image);
                let inputs = vec![("pixel_values", Tensor::from_array((shape, pixels))?.into())];
                let _card = self.card.as_ref().map(lock);
                Ok(rows(&mut lock(&self.vision), inputs, Some("image_embeds"))?.remove(0))
            }).collect();
        }
        let cut: Vec<_> = images.iter().map(picture::patches).collect();
        let most = cut.iter().map(|(_, places)| places.len()).max().unwrap_or(0);
        let (mut pixels, mut places) = (Vec::new(), Vec::new());
        for (values, at) in &cut {
            pixels.extend(values);
            pixels.resize(pixels.len() + (most - at.len()) * 3 * PATCH * PATCH, 0.0);
            places.extend(at.iter().flatten());
            places.resize(places.len() + (most - at.len()) * 2, -1);
        }
        let inputs = vec![
            ("pixel_values", Tensor::from_array(([cut.len(), most, 3 * PATCH * PATCH], pixels))?.into()),
            ("pixel_position_ids", Tensor::from_array(([cut.len(), most, 2], places))?.into()),
        ];
        let features = {
            let _card = self.card.as_ref().map(lock);
            rows(&mut lock(&self.vision), inputs, None)?
        };
        let tokens: Vec<_> = cut.iter().map(|(_, places)| {
            let count = places.len() / (POOL * POOL);
            debug_assert!(count <= IMAGE_TOKENS);
            [&[START, IMAGE_START][..], &vec![IMAGE; count], &[IMAGE_END, END]].concat()
        }).collect();
        self.read(&tokens, &features)
    }
}
