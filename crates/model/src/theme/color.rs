//! Palette colours in the premultiplied sRGBA format used in saved settings.

/// Four premultiplied sRGBA bytes in red, green, blue, alpha order.
///
/// Settings already store these four bytes as a JSON array. Keeping this
/// representation lets cached palettes from earlier versions load unchanged.
#[derive(
    Clone, Copy, Debug, Default, Eq, Hash, PartialEq, serde::Deserialize, serde::Serialize,
)]
pub struct Color32([u8; 4]);

impl Color32 {
    pub const TRANSPARENT: Self = Self([0; 4]);
    pub const BLACK: Self = Self::from_gray(0);
    pub const WHITE: Self = Self::from_gray(255);
    pub const GRAY: Self = Self::from_gray(160);
    pub const RED: Self = Self::from_rgb(255, 0, 0);
    pub const GREEN: Self = Self::from_rgb(0, 255, 0);
    pub const BLUE: Self = Self::from_rgb(0, 0, 255);

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }

    pub const fn from_gray(value: u8) -> Self {
        Self::from_rgb(value, value, value)
    }

    pub const fn from_black_alpha(a: u8) -> Self {
        Self([0, 0, 0, a])
    }

    pub const fn from_rgba_premultiplied(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self([r, g, b, a])
    }

    pub const fn from_rgba_unmultiplied(r: u8, g: u8, b: u8, a: u8) -> Self {
        const fn premultiply(channel: u8, alpha: u8) -> u8 {
            ((channel as u16 * alpha as u16 + 127) / 255) as u8
        }
        Self([premultiply(r, a), premultiply(g, a), premultiply(b, a), a])
    }

    pub const fn r(self) -> u8 {
        self.0[0]
    }

    pub const fn g(self) -> u8 {
        self.0[1]
    }

    pub const fn b(self) -> u8 {
        self.0[2]
    }

    pub const fn a(self) -> u8 {
        self.0[3]
    }

    pub const fn to_array(self) -> [u8; 4] {
        self.0
    }

    pub fn to_srgba_unmultiplied(self) -> [u8; 4] {
        let [r, g, b, a] = self.0;
        if a == 0 || a == 255 {
            return self.0;
        }
        let factor = 255.0 / f32::from(a);
        let unpremultiply = |channel| (factor * f32::from(channel)).round() as u8;
        [unpremultiply(r), unpremultiply(g), unpremultiply(b), a]
    }

    /// Scales all premultiplied channels in sRGB space, including alpha.
    pub fn gamma_multiply(self, factor: f32) -> Self {
        Self(
            self.0
                .map(|channel| (f32::from(channel) * factor).round() as u8),
        )
    }

    /// Interpolates the premultiplied channels in sRGB space.
    pub fn lerp_to_gamma(self, other: Self, weight: f32) -> Self {
        Self(std::array::from_fn(|i| {
            (f32::from(self.0[i]) * (1.0 - weight) + f32::from(other.0[i]) * weight).round() as u8
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::Color32;

    #[test]
    fn cached_translucent_colours_keep_their_premultiplied_bytes() {
        let past = "[64,32,16,128]";
        let color: Color32 = serde_json::from_str(past).unwrap();
        assert_eq!(color.to_srgba_unmultiplied(), [128, 64, 32, 128]);
        assert_eq!(color, Color32::from_rgba_unmultiplied(128, 64, 32, 128));
        assert_eq!(serde_json::to_string(&color).unwrap(), past);
    }
}
