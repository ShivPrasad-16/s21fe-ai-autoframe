//! Real-time pure-Rust subject/face detector operating directly on Android YUV_420_888 planes.
//!
//! Designed for Samsung Galaxy S21 FE (Snapdragon 888 / Exynos 2100) to run in < 2 ms per frame
//! by downsampling to a compact analysis grid, computing YCbCr skin-chroma + luma-contrast +
//! temporal-motion scores, building an integral image (summed-area table), and running
//! multi-scale sliding-window scoring with Non-Maximum Suppression (NMS).

use crate::types::{Detection, Rect};

const GRID_W: usize = 96;
const GRID_H: usize = 96;

/// Reusable scratch buffers to achieve zero heap allocations per frame.
pub struct SubjectDetector {
    grid_w: usize,
    grid_h: usize,
    luma: Vec<f32>,
    cb_grid: Vec<f32>,
    cr_grid: Vec<f32>,
    prev_luma: Vec<f32>,
    score_map: Vec<f32>,
    motion_map: Vec<f32>,
    integral_score: Vec<f32>,
    integral_motion: Vec<f32>,
    has_prev: bool,
}

impl SubjectDetector {
    pub fn new() -> Self {
        let n = GRID_W * GRID_H;
        let sat_n = (GRID_W + 1) * (GRID_H + 1);
        Self {
            grid_w: GRID_W,
            grid_h: GRID_H,
            luma: vec![0.0; n],
            cb_grid: vec![128.0; n],
            cr_grid: vec![128.0; n],
            prev_luma: vec![0.0; n],
            score_map: vec![0.0; n],
            motion_map: vec![0.0; n],
            integral_score: vec![0.0; sat_n],
            integral_motion: vec![0.0; sat_n],
            has_prev: false,
        }
    }

    pub fn grid_dims(&self) -> (usize, usize) {
        (self.grid_w, self.grid_h)
    }

    pub fn grids(&self) -> (&[f32], &[f32], &[f32], &[f32]) {
        (&self.luma, &self.cb_grid, &self.cr_grid, &self.motion_map)
    }

    pub fn reset(&mut self) {
        self.has_prev = false;
        self.prev_luma.fill(0.0);
    }

    /// Updates internal YCbCr + motion grids from `YUV_420_888` planes.
    #[allow(clippy::too_many_arguments)]
    pub fn update_grids_yuv420(
        &mut self,
        width: usize,
        height: usize,
        y_plane: &[u8],
        y_row_stride: usize,
        u_plane: &[u8],
        v_plane: &[u8],
        uv_row_stride: usize,
        uv_pixel_stride: usize,
        rotation_deg: i32,
    ) {
        if width < 16 || height < 16 {
            return;
        }
        self.sample_yuv_to_grid(
            width,
            height,
            y_plane,
            y_row_stride,
            u_plane,
            v_plane,
            uv_row_stride,
            uv_pixel_stride,
            rotation_deg,
        );
    }

    /// Runs auto-mode multi-scale person + moving-object detection on the already-sampled grids.
    pub fn detect_from_grids(&mut self) -> Vec<Detection> {
        self.build_integral_images();
        let candidates = self.scan_multiscale();
        non_max_suppression(candidates, 0.35, 5)
    }

    /// Detects subjects from Android `YUV_420_888` planes and returns detections in upright
    /// normalized `[0.0, 1.0]` coordinates after applying `rotation_deg` (`0, 90, 180, 270`).
    #[allow(clippy::too_many_arguments)]
    pub fn detect_yuv420(
        &mut self,
        width: usize,
        height: usize,
        y_plane: &[u8],
        y_row_stride: usize,
        u_plane: &[u8],
        v_plane: &[u8],
        uv_row_stride: usize,
        uv_pixel_stride: usize,
        rotation_deg: i32,
    ) -> Vec<Detection> {
        if width < 16 || height < 16 {
            return Vec::new();
        }

        self.update_grids_yuv420(
            width,
            height,
            y_plane,
            y_row_stride,
            u_plane,
            v_plane,
            uv_row_stride,
            uv_pixel_stride,
            rotation_deg,
        );

        self.detect_from_grids()
    }

    /// Samples YUV_420_888 directly into the upright analysis grid without full-frame conversion.
    #[allow(clippy::too_many_arguments)]
    fn sample_yuv_to_grid(
        &mut self,
        src_w: usize,
        src_h: usize,
        y_plane: &[u8],
        y_row_stride: usize,
        u_plane: &[u8],
        v_plane: &[u8],
        uv_row_stride: usize,
        uv_pixel_stride: usize,
        rotation_deg: i32,
    ) {
        let gw = self.grid_w;
        let gh = self.grid_h;
        let rot = ((rotation_deg % 360) + 360) % 360;

        for gy in 0..gh {
            let ny = (gy as f32 + 0.5) / gh as f32;
            for gx in 0..gw {
                let nx = (gx as f32 + 0.5) / gw as f32;

                // Map upright normalized (nx, ny) back to sensor coordinates.
                let (sx_norm, sy_norm) = match rot {
                    90 => (ny, 1.0 - nx),
                    180 => (1.0 - nx, 1.0 - ny),
                    270 => (1.0 - ny, nx),
                    _ => (nx, ny),
                };

                let sx = ((sx_norm * src_w as f32) as usize).min(src_w - 1);
                let sy = ((sy_norm * src_h as f32) as usize).min(src_h - 1);

                let y_idx = sy * y_row_stride + sx;
                let uv_idx = (sy >> 1) * uv_row_stride + (sx >> 1) * uv_pixel_stride;

                let y_val = y_plane.get(y_idx).copied().unwrap_or(128) as f32;
                let cb_val = u_plane.get(uv_idx).copied().unwrap_or(128) as f32;
                let cr_val = v_plane.get(uv_idx).copied().unwrap_or(128) as f32;

                let idx = gy * gw + gx;
                let prev = self.luma[idx];
                self.prev_luma[idx] = prev;
                self.luma[idx] = y_val;
                self.cb_grid[idx] = cb_val;
                self.cr_grid[idx] = cr_val;

                let motion = if self.has_prev {
                    ((y_val - prev).abs() / 28.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.motion_map[idx] = motion;

                // Combine skin-tone likelihood (people) with motion salience (people & moving objects).
                let skin = skin_likelihood(y_val, cb_val, cr_val);
                self.score_map[idx] = skin.max(motion * 0.85).clamp(0.0, 1.0);
            }
        }
        self.has_prev = true;
    }

    fn build_integral_images(&mut self) {
        let gw = self.grid_w;
        let gh = self.grid_h;
        let sat_w = gw + 1;

        self.integral_score.fill(0.0);
        self.integral_motion.fill(0.0);

        for y in 0..gh {
            let mut row_s = 0.0;
            let mut row_m = 0.0;
            for x in 0..gw {
                let idx = y * gw + x;
                row_s += self.score_map[idx];
                row_m += self.motion_map[idx];

                let sat_idx = (y + 1) * sat_w + (x + 1);
                let above_idx = y * sat_w + (x + 1);
                self.integral_score[sat_idx] = self.integral_score[above_idx] + row_s;
                self.integral_motion[sat_idx] = self.integral_motion[above_idx] + row_m;
            }
        }
    }

    #[inline]
    fn box_mean(sat: &[f32], sat_w: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f32 {
        let area = ((x1 - x0) * (y1 - y0)) as f32;
        if area <= 0.0 {
            return 0.0;
        }
        let sum = sat[y1 * sat_w + x1] - sat[y0 * sat_w + x1] - sat[y1 * sat_w + x0]
            + sat[y0 * sat_w + x0];
        sum / area
    }

    /// Scans multi-scale windows over the integral image to propose face/subject regions.
    fn scan_multiscale(&self) -> Vec<Detection> {
        let gw = self.grid_w;
        let gh = self.grid_h;
        let sat_w = gw + 1;

        // Candidate window sizes in grid cells (covering ~10% to ~52% of frame).
        let scales: &[(usize, usize)] = &[
            (10, 12),
            (14, 17),
            (20, 24),
            (28, 34),
            (38, 46),
            (48, 56),
        ];

        let mut proposals = Vec::new();

        for &(win_w, win_h) in scales {
            if win_w >= gw || win_h >= gh {
                continue;
            }
            let step = (win_w / 4).max(2);
            let mut y = 0;
            while y + win_h <= gh {
                let mut x = 0;
                while x + win_w <= gw {
                    let inner_mean =
                        Self::box_mean(&self.integral_score, sat_w, x, y, x + win_w, y + win_h);

                    if inner_mean > 0.22 {
                        // Center-surround contrast: face region should stand out from immediate ring.
                        let pad_x = (win_w / 3).max(2);
                        let pad_y = (win_h / 3).max(2);
                        let ox0 = x.saturating_sub(pad_x);
                        let oy0 = y.saturating_sub(pad_y);
                        let ox1 = (x + win_w + pad_x).min(gw);
                        let oy1 = (y + win_h + pad_y).min(gh);
                        let outer_mean =
                            Self::box_mean(&self.integral_score, sat_w, ox0, oy0, ox1, oy1);

                        // Eye/brow contrast feature: upper-middle band darker than cheek band.
                        let eye_y0 = y + (win_h * 22) / 100;
                        let eye_y1 = y + (win_h * 45) / 100;
                        let cheek_y0 = y + (win_h * 48) / 100;
                        let cheek_y1 = y + (win_h * 72) / 100;
                        let eye_luma = self.region_luma_mean(x + 2, eye_y0, x + win_w - 2, eye_y1);
                        let cheek_luma =
                            self.region_luma_mean(x + 2, cheek_y0, x + win_w - 2, cheek_y1);
                        let facial_contrast =
                            ((cheek_luma - eye_luma) / 36.0).clamp(0.0, 1.0);

                        let contrast = (inner_mean - outer_mean * 0.72).clamp(0.0, 1.0);
                        let motion = Self::box_mean(
                            &self.integral_motion,
                            sat_w,
                            x,
                            y,
                            x + win_w,
                            y + win_h,
                        );

                        let confidence = (inner_mean * 0.45
                            + contrast * 0.30
                            + facial_contrast * 0.10
                            + motion * 0.15)
                            .clamp(0.0, 1.0);

                        if confidence >= 0.28 {
                            proposals.push(Detection {
                                bbox: Rect::new(
                                    x as f32 / gw as f32,
                                    y as f32 / gh as f32,
                                    win_w as f32 / gw as f32,
                                    win_h as f32 / gh as f32,
                                ),
                                confidence,
                                motion_score: motion,
                            });
                        }
                    }
                    x += step;
                }
                y += step;
            }
        }

        proposals
    }

    fn region_luma_mean(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> f32 {
        if x1 <= x0 || y1 <= y0 {
            return 128.0;
        }
        let mut sum = 0.0;
        let mut count = 0usize;
        for y in y0..y1 {
            let row = y * self.grid_w;
            for x in x0..x1 {
                sum += self.luma[row + x];
                count += 1;
            }
        }
        if count == 0 {
            128.0
        } else {
            sum / count as f32
        }
    }
}

impl Default for SubjectDetector {
    fn default() -> Self {
        Self::new()
    }
}

/// Soft Gaussian skin-tone likelihood in YCbCr color space.
#[inline]
fn skin_likelihood(y: f32, cb: f32, cr: f32) -> f32 {
    if y < 32.0 || y > 245.0 {
        return 0.0;
    }
    // Standard YCbCr skin cluster centered around (Cb=105, Cr=152).
    let dcb = (cb - 105.0) / 18.0;
    let dcr = (cr - 152.0) / 16.0;
    let dist2 = dcb * dcb + dcr * dcr;
    (-0.5 * dist2).exp()
}

/// Greedy Non-Maximum Suppression keeping up to `max_detections`.
fn non_max_suppression(
    mut dets: Vec<Detection>,
    iou_threshold: f32,
    max_detections: usize,
) -> Vec<Detection> {
    dets.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut kept: Vec<Detection> = Vec::with_capacity(max_detections);
    for det in dets {
        if kept.len() >= max_detections {
            break;
        }
        let overlaps = kept
            .iter()
            .any(|k| k.bbox.iou(&det.bbox) > iou_threshold);
        if !overlaps {
            kept.push(det);
        }
    }
    kept
}
