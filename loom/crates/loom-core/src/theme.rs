//! 设计令牌：从原 `src/index.css` 原值移植，供 GPUI Kit 主题与绘制共用。

/// sRGB 近似值（GPUI 的 `Rgba` 走 0..1 浮点）；与 oklch 原值误差在 2/255 内。
pub const CANVAS: u32 = 0xFFFF_FFFF;
pub const BG: u32 = 0xFFFC_FCFD;
pub const CARD: u32 = 0xFFFF_FFFF;
pub const SUNKEN: u32 = 0xFFF7_F7F9;
pub const HOVER: u32 = 0xFFF4_F4F7;
pub const FG: u32 = 0xFF25_272D;
pub const FG2: u32 = 0xFF55_5763;
pub const MUTED: u32 = 0xFF77_7A87;
pub const LINE: u32 = 0xFFED_EDF1;
pub const LINE_STRONG: u32 = 0xFFD6_D7DE;
pub const ACCENT: u32 = 0xFF2B_6DF2;
pub const ACCENT_STRONG: u32 = 0xFF1F_55C8;
pub const ACCENT_SOFT: u32 = 0xFFF0_F5FF;
pub const OK: u32 = 0xFF1F_9F68;
pub const WARN: u32 = 0xFFD1_8000;
pub const BAD: u32 = 0xFFE0_4D2E;
pub const INFO: u32 = 0xFF16_98B6;

pub const RADIUS_CONTROL: f32 = 8.0;
pub const RADIUS_CARD: f32 = 20.0;
pub const GAP: f32 = 8.0;
pub const DUR_1_MS: u64 = 120;
pub const DUR_2_MS: u64 = 180;
pub const DUR_3_MS: u64 = 240;
pub const DUR_4_MS: u64 = 400;

/// 标准字号阶梯（大档整体 +1~2px）。
pub const FONT_SIZES: [f32; 7] = [12.0, 13.0, 14.0, 18.0, 20.0, 24.0, 28.0];
pub const FONT_SIZES_LARGE: [f32; 7] = [13.0, 15.0, 16.0, 20.0, 24.0, 28.0, 32.0];

pub fn font_size(level: usize, large: bool) -> f32 {
    let sizes = if large { FONT_SIZES_LARGE } else { FONT_SIZES };
    sizes.get(level).copied().unwrap_or(14.0)
}
