use crate::render::{Background, image_format::ImageFormat, size::Size};
use cairo::{Context, Filter, Format, ImageSurface, SurfacePattern};

/// Paints the raster background over the map's logical area. A format without
/// alpha gets white first, so a gap in the raster's coverage is not black.
pub fn render(
    context: &Context,
    background: &Background,
    format: ImageFormat,
    size: Size<u32>,
) -> cairo::Result<()> {
    context.save()?;

    context.rectangle(0.0, 0.0, size.width as f64, size.height as f64);
    context.clip();

    if !format.has_alpha() {
        context.set_source_rgb(1.0, 1.0, 1.0);
        context.paint()?;
    }

    let mut surface = ImageSurface::create(Format::ARgb32, background.width, background.height)?;

    {
        let stride = surface.stride() as usize;
        let src_stride = background.stride as usize;
        let row_len = background.width as usize * 4;
        let mut data = surface.data().map_err(|_| cairo::Error::SurfaceFinished)?;

        for y in 0..background.height as usize {
            data[y * stride..y * stride + row_len]
                .copy_from_slice(&background.data[y * src_stride..y * src_stride + row_len]);
        }
    }

    context.translate(background.origin.0, background.origin.1);
    context.scale(background.pixel_size, background.pixel_size);

    let pattern = SurfacePattern::create(&surface);

    pattern.set_filter(Filter::Good);

    context.set_source(&pattern)?;
    context.paint()?;

    context.restore()
}
