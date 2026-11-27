// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Person segmentation with the MediaPipe selfie segmentation model (ONNX).
//!
//! Model I/O: input `[1, 3, H, W]` float32 RGB in `0..1`, output a single-channel alpha mask of
//! `H x W` with values in `0..1` (1 = person).

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::{TensorRef, ValueType};

pub struct Segmenter {
    session: Session,
    pub width: u32,
    pub height: u32,
    resizer: Resizer,
    small: Image<'static>,
    input: Vec<f32>,
}

impl Segmenter {
    pub fn new(model: &Path, onnxruntime: &Path, threads: usize) -> Result<Self> {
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
            .commit_from_file(model)
            .with_context(|| format!("loading model {}", model.display()))?;

        let input = session
            .inputs()
            .first()
            .ok_or_else(|| anyhow!("model has no input"))?;
        let ValueType::Tensor { shape, .. } = input.dtype() else {
            bail!("model input is not a tensor");
        };
        // Expect NCHW with fixed spatial dims.
        let dims: Vec<i64> = shape.iter().copied().collect();
        if dims.len() != 4 || dims[1] != 3 || dims[2] <= 0 || dims[3] <= 0 {
            bail!("unexpected model input shape {dims:?}, want [1, 3, H, W]");
        }
        let (height, width) = (dims[2] as u32, dims[3] as u32);
        log::info!(
            "model: {} input {:?} -> output {:?}",
            model.display(),
            dims,
            session.outputs().first().map(|o| o.dtype().to_string())
        );

        Ok(Self {
            session,
            width,
            height,
            resizer: Resizer::new(),
            small: Image::new(width, height, PixelType::U8x3),
            input: vec![0.0; (width * height * 3) as usize],
        })
    }

    /// Runs the model on a full-size RGB24 frame and writes the `width * height` person-probability
    /// mask into `mask`.
    pub fn run(&mut self, rgb: &[u8], w: u32, h: u32, mask: &mut [f32]) -> Result<()> {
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
        let outputs = self.session.run(ort::inputs![TensorRef::from_array_view((
            shape,
            &self.input[..]
        ))?])?;
        let (_, out) = outputs[0].try_extract_tensor::<f32>()?;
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
}
