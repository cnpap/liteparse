//! Exercise the embedded entry points with the real PDFium library.

use liteparse::types::PdfInput;
use liteparse::{LiteParse, LiteParseConfig, LiteParseError};

const PDF: &[u8] = include_bytes!("../../../integration_tests_data/sample.pdf");

#[tokio::test]
async fn parse_render_and_batch_from_bytes() -> Result<(), LiteParseError> {
    let parser = LiteParse::embedded(LiteParseConfig {
        ocr_enabled: false,
        quiet: true,
        ..Default::default()
    })?;
    let input = || PdfInput::Bytes(PDF.to_vec());
    let parsed = parser.parse_input(input()).await?;
    assert!(!parsed.text.trim().is_empty());

    let screenshots = parser.screenshot_input(input(), Some(vec![1])).await?;
    assert_eq!(screenshots.len(), 1);
    let image = image::load_from_memory(&screenshots[0].image_bytes)?;
    assert_eq!(image.width(), screenshots[0].width);
    assert!(!parser.is_complex(input()).await?.is_empty());

    let mut batch = parser.open_batch_session(input(), 1).await?;
    assert_eq!(batch.total_pages(), parsed.total_pages);
    assert_eq!(
        batch.next_batch().await?.unwrap().result.pages[0].text,
        parsed.pages[0].text
    );
    Ok(())
}

#[tokio::test]
async fn rejects_implicit_io() -> Result<(), LiteParseError> {
    let parser = LiteParse::embedded(LiteParseConfig {
        ocr_enabled: true,
        ..Default::default()
    })?;
    assert!(matches!(
        parser
            .parse("../../integration_tests_data/sample.pdf")
            .await,
        Err(LiteParseError::Config(_))
    ));
    assert!(matches!(
        parser
            .parse_input(PdfInput::Bytes(b"not a PDF".to_vec()))
            .await,
        Err(LiteParseError::Conversion(_))
    ));
    assert!(matches!(
        parser.parse_input(PdfInput::Bytes(PDF.to_vec())).await,
        Err(LiteParseError::Config(_))
    ));
    Ok(())
}

#[tokio::test]
async fn svg_ignores_host_images() -> Result<(), LiteParseError> {
    let dir = tempfile::tempdir()?;
    let host = dir.path().join("host.png");
    image::RgbImage::from_pixel(16, 16, image::Rgb([255, 0, 0])).save(&host)?;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
        <rect width="16" height="16" fill="blue"/>
        <image width="16" height="16" href="{}"/>
        </svg>"#,
        host.display()
    );
    let pdf = liteparse::image_pdf::pdf_or_image_to_pdf(svg.into_bytes())?;
    let parser = LiteParse::embedded(LiteParseConfig {
        ocr_enabled: false,
        quiet: true,
        ..Default::default()
    })?;
    let pages = parser
        .screenshot_input(PdfInput::Bytes(pdf), Some(vec![1]))
        .await?;
    let image = image::load_from_memory(&pages[0].image_bytes)?.to_rgb8();
    assert_eq!(
        image.get_pixel(image.width() / 2, image.height() / 2).0,
        [0, 0, 255]
    );
    Ok(())
}
