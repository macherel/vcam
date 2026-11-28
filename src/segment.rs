// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Person segmentation / matting with ONNX models. Two model families are supported and detected
//! from the model's inputs:
//!
//! - **MediaPipe selfie segmentation** (`models/mediapipe_selfie_segmentation_landscape.onnx`):
//!   input `[1, 3, H, W]` RGB in `0..1` at a fixed size (256x144), output a person probability
//!   map. Tiny and fast (~2 ms), but coarse: blocky edges, unsure around chairs and hair.
//! - **Robust Video Matting** (`models/rvm_mobilenetv3_fp32.onnx`, see
//!   `scripts/fetch-rvm.sh`): a real matting model with recurrent state, so it uses previous
//!   frames to stay stable. Inputs `src [1,3,H,W]`, recurrent states `r1i..r4i`, and
//!   `downsample_ratio`; outputs alpha `pha [1,1,H,W]` and the next states `r1o..r4o`. Much
//!   better edges (hair, neck, ears) and background/chair separation, at a higher CPU cost.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::{TensorRef, ValueType};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ModelKind {
    /// Per-frame probability map; needs temporal smoothing and a contrast curve.
    Selfie,
    /// Recurrent matting model; output is already a stable alpha matte.
    Rvm,
}

pub struct Segmenter {
    session: Session,
    pub kind: ModelKind,
    /// Resolution of the produced mask (== model input resolution).
    pub width: u32,
    pub height: u32,
    resizer: Resizer,
    small: Image<'static>,
    input: Vec<f32>,
    /// RVM only: recurrent states r1..r4 (shape, data), fed back every frame.
    rec: [([usize; 4], Vec<f32>); 4],
    pub downsample_ratio: f32,
}

impl Segmenter {
    /// `rvm_size` is the (width, height) fed to RVM models; ignored for fixed-size models.
    pub fn new(
        model: &Path,
        onnxruntime: &Path,
        threads: usize,
        rvm_size: (u32, u32),
    ) -> Result<Self> {
        let env = ort::init_from(onnxruntime)
            .map_err(|e| {
                anyhow!(
                    "loading ONNX Runtime from {}: {e} (run scripts/fetch-onnxruntime.sh)",
                    onnxruntime.display()
                )
            })?
            .with_name("vcam")
            .with_telemetry(false)
            .build()?;
        let session = Session::builder(&env)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| anyhow!("{e}"))?
            .with_intra_threads(threads)
            .map_err(|e| anyhow!("{e}"))?
            // Worker threads sleep instead of busy-waiting between runs: frees the cores for
            // compositing and other apps (the video call itself), and saves battery.
            .with_intra_op_spinning(false)
            .map_err(|e| anyhow!("{e}"))?
            .commit_from_file(model)
            .with_context(|| format!("loading model {}", model.display()))?;

        let kind = if session.inputs().iter().any(|i| i.name() == "r1i") {
            ModelKind::Rvm
        } else {
            ModelKind::Selfie
        };

        let (width, height) = match kind {
            ModelKind::Rvm => rvm_size,
            ModelKind::Selfie => {
                let input = session
                    .inputs()
                    .first()
                    .ok_or_else(|| anyhow!("model has no input"))?;
                let ValueType::Tensor { shape, .. } = input.dtype() else {
                    bail!("model input is not a tensor");
                };
                let dims: Vec<i64> = shape.iter().copied().collect();
                if dims.len() != 4 || dims[1] != 3 || dims[2] <= 0 || dims[3] <= 0 {
                    bail!("unexpected model input shape {dims:?}, want [1, 3, H, W]");
                }
                (dims[3] as u32, dims[2] as u32)
            }
        };
        // RVM runs its backbone at `size * ratio`. ~192 px wide is the sweet spot for a webcam frame:
        // lower lets the chair leak into the matte, higher costs a lot more CPU for little gain.
        let downsample_ratio = (192.0 / width as f32).min(1.0);
        log::info!(
            "model: {} ({kind:?}), {width}x{height}{}",
            model.display(),
            if kind == ModelKind::Rvm {
                format!(", downsample_ratio {downsample_ratio:.3}")
            } else {
                String::new()
            }
        );

        Ok(Self {
            session,
            kind,
            width,
            height,
            resizer: Resizer::new(),
            small: Image::new(width, height, PixelType::U8x3),
            input: vec![0.0; (width * height * 3) as usize],
            rec: std::array::from_fn(|_| ([1, 1, 1, 1], vec![0.0])),
            downsample_ratio,
        })
    }

    /// Runs the model on a full-size RGB24 frame and writes the `width * height` person
    /// alpha/probability (0..1) into `mask`.
    ///
    /// RVM also estimates the person's colours with the background removed; that goes into `fgr`
    /// as RGB24 at mask resolution (left empty for other models). Blending with it instead of the
    /// raw frame where alpha is partial keeps background colours out of the soft edges.
    pub fn run(
        &mut self,
        rgb: &[u8],
        w: u32,
        h: u32,
        mask: &mut [f32],
        fgr: &mut Vec<u8>,
    ) -> Result<()> {
        let src = ImageRef::new(w, h, rgb, PixelType::U8x3)?;
        self.resizer.resize(
            &src,
            &mut self.small,
            &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)),
        )?;

        // Interleaved u8 RGB -> planar f32 in 0..1.
        let n = (self.width * self.height) as usize;
        let (r, rest) = self.input.split_at_mut(n);
        let (g, b) = rest.split_at_mut(n);
        for (i, px) in self.small.buffer().as_chunks::<3>().0.iter().enumerate() {
            r[i] = px[0] as f32 * (1.0 / 255.0);
            g[i] = px[1] as f32 * (1.0 / 255.0);
            b[i] = px[2] as f32 * (1.0 / 255.0);
        }
        let shape = [1usize, 3, self.height as usize, self.width as usize];
        let src = TensorRef::from_array_view((shape, &self.input[..]))?;

        match self.kind {
            ModelKind::Selfie => {
                fgr.clear();
                let outputs = self.session.run(ort::inputs![src])?;
                copy_mask(outputs[0].try_extract_tensor::<f32>()?.1, mask)
            }
            ModelKind::Rvm => {
                let ratio = [self.downsample_ratio];
                let [r1, r2, r3, r4] = &self.rec;
                let outputs = self.session.run(ort::inputs![
                    "src" => src,
                    "r1i" => TensorRef::from_array_view((r1.0, &r1.1[..]))?,
                    "r2i" => TensorRef::from_array_view((r2.0, &r2.1[..]))?,
                    "r3i" => TensorRef::from_array_view((r3.0, &r3.1[..]))?,
                    "r4i" => TensorRef::from_array_view((r4.0, &r4.1[..]))?,
                    "downsample_ratio" => TensorRef::from_array_view(([1usize], &ratio[..]))?,
                ])?;
                for (state, name) in self.rec.iter_mut().zip(["r1o", "r2o", "r3o", "r4o"]) {
                    let (shape, data) = outputs[name].try_extract_tensor::<f32>()?;
                    let dims: [usize; 4] = std::array::from_fn(|i| shape[i] as usize);
                    state.0 = dims;
                    state.1.clear();
                    state.1.extend_from_slice(data);
                }
                // Planar f32 [1,3,H,W] -> interleaved RGB24.
                let planes = outputs["fgr"].try_extract_tensor::<f32>()?.1;
                if planes.len() != n * 3 {
                    bail!("fgr has {} values, expected {}", planes.len(), n * 3);
                }
                let (r, rest) = planes.split_at(n);
                let (g, b) = rest.split_at(n);
                fgr.resize(n * 3, 0);
                for (i, px) in fgr.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    *px = [r[i], g[i], b[i]].map(|c| (c * 255.0 + 0.5).clamp(0.0, 255.0) as u8);
                }
                copy_mask(outputs["pha"].try_extract_tensor::<f32>()?.1, mask)
            }
        }
    }
}

fn copy_mask(out: &[f32], mask: &mut [f32]) -> Result<()> {
    if out.len() != mask.len() {
        bail!(
            "model output has {} values, expected {}",
            out.len(),
            mask.len()
        );
    }
    mask.copy_from_slice(out);
    Ok(())
}
