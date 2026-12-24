use fast_image_resize::{FilterType as FirFilter, ResizeAlg, ResizeOptions, Resizer};
use image::{
    DynamicImage, ImageBuffer, Luma, LumaA, Rgb, RgbImage, Rgba, RgbaImage,
    imageops::{self, FilterType as ImageFilter},
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Filter {
    Lanczos3,
    Bilinear,
}

impl Filter {
    fn fir(self) -> FirFilter {
        match self {
            Self::Lanczos3 => FirFilter::Lanczos3,
            Self::Bilinear => FirFilter::Bilinear,
        }
    }

    fn fallback(self) -> ImageFilter {
        match self {
            Self::Lanczos3 => ImageFilter::Lanczos3,
            Self::Bilinear => ImageFilter::Triangle,
        }
    }
}

/// Match `image::DynamicImage::resize` aspect-preserving dimensions.
pub(super) fn fit_dimensions(width: u32, height: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (width, height);
    }
    let wratio = f64::from(max_w) / f64::from(width);
    let hratio = f64::from(max_h) / f64::from(height);
    let ratio = wratio.min(hratio);
    let nw = ((f64::from(width) * ratio).round() as u64).clamp(1, u64::from(u32::MAX)) as u32;
    let nh = ((f64::from(height) * ratio).round() as u64).clamp(1, u64::from(u32::MAX)) as u32;
    (nw, nh)
}

fn options(filter: Filter, fill: bool) -> ResizeOptions {
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(filter.fir()))
        .use_alpha(false);
    if fill {
        options.fit_into_destination(Some((0.5, 0.5)))
    } else {
        options
    }
}

fn resize_dynamic_impl(
    image: &DynamicImage,
    width: u32,
    height: u32,
    filter: Filter,
    fill: bool,
) -> DynamicImage {
    let width = width.max(1);
    let height = height.max(1);
    if image.width() == width && image.height() == height {
        return image.clone();
    }
    if image.width() == 0 || image.height() == 0 {
        return fallback_dynamic(image, width, height, filter, fill);
    }
    let opts = options(filter, fill);
    let mut resizer = Resizer::new();
    let resized = match image {
        DynamicImage::ImageRgb8(src) => {
            let mut dst = RgbImage::new(width, height);
            resizer
                .resize(src, &mut dst, Some(&opts))
                .ok()
                .map(move |()| DynamicImage::ImageRgb8(dst))
        }
        DynamicImage::ImageRgba8(src) => {
            let mut dst = RgbaImage::new(width, height);
            resizer
                .resize(src, &mut dst, Some(&opts))
                .ok()
                .map(move |()| DynamicImage::ImageRgba8(dst))
        }
        DynamicImage::ImageLuma8(src) => {
            let mut dst = ImageBuffer::<Luma<u8>, Vec<u8>>::new(width, height);
            resizer
                .resize(src, &mut dst, Some(&opts))
                .ok()
                .map(move |()| DynamicImage::ImageLuma8(dst))
        }
        DynamicImage::ImageLumaA8(src) => {
            let mut dst = ImageBuffer::<LumaA<u8>, Vec<u8>>::new(width, height);
            resizer
                .resize(src, &mut dst, Some(&opts))
                .ok()
                .map(move |()| DynamicImage::ImageLumaA8(dst))
        }
        DynamicImage::ImageLuma16(src) => {
            let mut dst = ImageBuffer::<Luma<u16>, Vec<u16>>::new(width, height);
            resizer
                .resize(src, &mut dst, Some(&opts))
                .ok()
                .map(move |()| DynamicImage::ImageLuma16(dst))
        }
        DynamicImage::ImageLumaA16(src) => {
            let mut dst = ImageBuffer::<LumaA<u16>, Vec<u16>>::new(width, height);
            resizer
                .resize(src, &mut dst, Some(&opts))
                .ok()
                .map(move |()| DynamicImage::ImageLumaA16(dst))
        }
        DynamicImage::ImageRgb16(src) => {
            let mut dst = ImageBuffer::<Rgb<u16>, Vec<u16>>::new(width, height);
            resizer
                .resize(src, &mut dst, Some(&opts))
                .ok()
                .map(move |()| DynamicImage::ImageRgb16(dst))
        }
        DynamicImage::ImageRgba16(src) => {
            let mut dst = ImageBuffer::<Rgba<u16>, Vec<u16>>::new(width, height);
            resizer
                .resize(src, &mut dst, Some(&opts))
                .ok()
                .map(move |()| DynamicImage::ImageRgba16(dst))
        }
        _ => None,
    };
    resized.unwrap_or_else(|| fallback_dynamic(image, width, height, filter, fill))
}

fn fallback_dynamic(
    image: &DynamicImage,
    width: u32,
    height: u32,
    filter: Filter,
    fill: bool,
) -> DynamicImage {
    if fill {
        image.resize_to_fill(width, height, filter.fallback())
    } else {
        image.resize_exact(width, height, filter.fallback())
    }
}

pub(super) fn fit_dynamic(
    image: &DynamicImage,
    max_w: u32,
    max_h: u32,
    filter: Filter,
) -> DynamicImage {
    let (width, height) = fit_dimensions(image.width(), image.height(), max_w, max_h);
    resize_dynamic_impl(image, width, height, filter, false)
}

pub(super) fn fit_rgba8(image: &RgbaImage, max_w: u32, max_h: u32, filter: Filter) -> RgbaImage {
    let (width, height) = fit_dimensions(image.width(), image.height(), max_w, max_h);
    if image.width() == width && image.height() == height {
        return image.clone();
    }
    let opts = options(filter, false);
    let mut dst = RgbaImage::new(width, height);
    if Resizer::new().resize(image, &mut dst, Some(&opts)).is_ok() {
        dst
    } else {
        imageops::resize(image, width, height, filter.fallback())
    }
}

pub(super) fn fit_rgb8(image: &RgbImage, max_w: u32, max_h: u32, filter: Filter) -> RgbImage {
    let (width, height) = fit_dimensions(image.width(), image.height(), max_w, max_h);
    if image.width() == width && image.height() == height {
        return image.clone();
    }
    let opts = options(filter, false);
    let mut dst = RgbImage::new(width, height);
    if Resizer::new().resize(image, &mut dst, Some(&opts)).is_ok() {
        dst
    } else {
        imageops::resize(image, width, height, filter.fallback())
    }
}

pub(super) fn exact_rgb8(
    image: &DynamicImage,
    width: u32,
    height: u32,
    filter: Filter,
) -> RgbImage {
    if let DynamicImage::ImageRgb8(src) = image {
        if src.width() == width && src.height() == height {
            return src.clone();
        }
        let width = width.max(1);
        let height = height.max(1);
        if src.width() > 0 && src.height() > 0 {
            let opts = options(filter, false);
            let mut dst = RgbImage::new(width, height);
            if Resizer::new().resize(src, &mut dst, Some(&opts)).is_ok() {
                return dst;
            }
        }
    }
    resize_dynamic_impl(image, width, height, filter, false).into_rgb8()
}

pub(super) fn exact_rgba8(
    image: &DynamicImage,
    width: u32,
    height: u32,
    filter: Filter,
) -> RgbaImage {
    if let DynamicImage::ImageRgba8(src) = image {
        if src.width() == width && src.height() == height {
            return src.clone();
        }
        let width = width.max(1);
        let height = height.max(1);
        if src.width() > 0 && src.height() > 0 {
            let opts = options(filter, false);
            let mut dst = RgbaImage::new(width, height);
            if Resizer::new().resize(src, &mut dst, Some(&opts)).is_ok() {
                return dst;
            }
        }
    }
    resize_dynamic_impl(image, width, height, filter, false).into_rgba8()
}

pub(super) fn fill_rgb8(image: &DynamicImage, width: u32, height: u32) -> RgbImage {
    if let DynamicImage::ImageRgb8(src) = image {
        if src.width() == width && src.height() == height {
            return src.clone();
        }
        let width = width.max(1);
        let height = height.max(1);
        if src.width() > 0 && src.height() > 0 {
            let opts = options(Filter::Bilinear, true);
            let mut dst = RgbImage::new(width, height);
            if Resizer::new().resize(src, &mut dst, Some(&opts)).is_ok() {
                return dst;
            }
        }
    }
    resize_dynamic_impl(image, width, height, Filter::Bilinear, true).into_rgb8()
}

pub(super) fn fill_rgba8(image: &DynamicImage, width: u32, height: u32) -> RgbaImage {
    if let DynamicImage::ImageRgba8(src) = image {
        if src.width() == width && src.height() == height {
            return src.clone();
        }
        let width = width.max(1);
        let height = height.max(1);
        if src.width() > 0 && src.height() > 0 {
            let opts = options(Filter::Bilinear, true);
            let mut dst = RgbaImage::new(width, height);
            if Resizer::new().resize(src, &mut dst, Some(&opts)).is_ok() {
                return dst;
            }
        }
    }
    resize_dynamic_impl(image, width, height, Filter::Bilinear, true).into_rgba8()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_dimensions_preserves_aspect_ratio_and_clamps_minimums() {
        assert_eq!(fit_dimensions(1200, 800, 512, 512), (512, 341));
        assert_eq!(fit_dimensions(1600, 1200, 320, 320), (320, 240));
        assert_eq!(fit_dimensions(1600, 1200, 1536, 1536), (1536, 1152));
        assert_eq!(fit_dimensions(100, 160, 80, 80), (50, 80));
        assert_eq!(fit_dimensions(10000, 1, 500, 500), (500, 1));
        assert_eq!(fit_dimensions(1, 10000, 500, 500), (1, 500));
        assert_eq!(fit_dimensions(1, 1, 1, 1), (1, 1));
    }

    #[test]
    fn simd_resizers_handle_rgb_rgba_16bit_and_extreme_aspects() {
        let uniform_rgb =
            DynamicImage::ImageRgb8(RgbImage::from_pixel(300, 200, Rgb([42, 99, 187])));
        let resized = exact_rgb8(&uniform_rgb, 120, 80, Filter::Lanczos3);
        assert_eq!(resized.dimensions(), (120, 80));
        assert_eq!(resized.get_pixel(60, 40).0, [42, 99, 187]);

        let filled = fill_rgb8(&uniform_rgb, 100, 100);
        assert_eq!(filled.dimensions(), (100, 100));
        assert_eq!(filled.get_pixel(50, 50).0, [42, 99, 187]);

        let uniform_rgba16 = DynamicImage::ImageRgba16(ImageBuffer::from_pixel(
            64,
            48,
            Rgba([1000u16, 20000, 50000, 32768]),
        ));
        let fitted = fit_dynamic(&uniform_rgba16, 32, 32, Filter::Lanczos3);
        assert_eq!(fitted.color(), image::ColorType::Rgba16);
        assert_eq!((fitted.width(), fitted.height()), (32, 24));

        let strip = DynamicImage::ImageRgb8(RgbImage::from_pixel(2000, 1, Rgb([10, 20, 30])));
        assert_eq!(fill_rgb8(&strip, 480, 1).dimensions(), (480, 1));
        assert_eq!(
            exact_rgb8(&strip, 1, 1, Filter::Lanczos3).dimensions(),
            (1, 1)
        );
    }
}
