//! The defects a practical test in Microsoft Word found, one test each, through the tools.

use docx_mcp_server::server::*;
use rmcp::handler::server::wrapper::Parameters;
use serde_json::Value;

fn json(s: &str) -> Value {
    serde_json::from_str(s).expect("tool returned valid JSON")
}

/// A server confined to a fresh directory, and a new blank document in it.
async fn server_with_document() -> (tempfile::TempDir, DocxServer, String) {
    let dir = tempfile::tempdir().expect("temp dir");
    let srv = DocxServer::with_policy(docx_mcp_server::FsPolicy::new(vec![dir
        .path()
        .to_path_buf()]));
    let r = srv
        .create_document(Parameters(CreateInput {
            title: None,
            format: None,
            data: None,
        }))
        .await;
    let handle = json(&r)["handle"].as_str().expect("handle").to_string();
    (dir, srv, handle)
}

async fn paragraph(srv: &DocxServer, handle: &str, index: usize, text: &str, style: Option<&str>) {
    srv.insert_paragraph(Parameters(InsertParaInput {
        document_handle: handle.to_string(),
        index,
        text: text.to_string(),
        style: style.map(str::to_string),
        page_break_before: None,
    }))
    .await;
}

/// The named part of a saved document.
fn part(path: &std::path::Path, name: &str) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

fn image_input(handle: &str, path: &str, width: Option<f64>, height: Option<f64>) -> ImageInput {
    ImageInput {
        document_handle: handle.to_string(),
        image_path: path.to_string(),
        width,
        height,
        rotation: None,
        flip_h: None,
        flip_v: None,
        crop: None,
        border_color: None,
        border_width: None,
        shadow_color: None,
        alt_text: None,
    }
}

/// A PNG header 640 x 400 pixels: enough for the server to read its size.
fn png_640x400() -> Vec<u8> {
    let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    data.extend_from_slice(&640u32.to_be_bytes());
    data.extend_from_slice(&400u32.to_be_bytes());
    data.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    data
}

#[tokio::test]
async fn d1_page_placeholder_in_a_footer_is_a_page_field() {
    let (dir, srv, handle) = server_with_document().await;
    paragraph(&srv, &handle, 0, "Body", None).await;
    srv.set_header_footer(Parameters(HeaderFooterInput {
        document_handle: handle.clone(),
        header: None,
        footer: Some("Page {{PAGE}} of {{NUMPAGES}}".into()),
    }))
    .await;
    let r = srv
        .save_document(Parameters(SaveInput {
            document_handle: handle,
            output_path: "d1.docx".into(),
            overwrite: None,
        }))
        .await;
    assert_eq!(json(&r)["replaced_existing"], false, "{r}");
    let footer = part(&dir.path().join("d1.docx"), "word/footer1.xml");
    assert!(!footer.contains("{{"), "{footer}");
    assert!(footer.contains(r#"w:instr=" PAGE ""#), "{footer}");
    assert!(footer.contains(r#"w:instr=" NUMPAGES ""#), "{footer}");
}

#[tokio::test]
async fn d2_table_of_contents_entries_are_in_the_text_with_page_numbers() {
    let (_dir, srv, handle) = server_with_document().await;
    paragraph(&srv, &handle, 0, "Overview", Some("Heading1")).await;
    paragraph(&srv, &handle, 1, "Details", Some("Heading2")).await;
    let r = srv
        .add_toc(Parameters(TocInput {
            document_handle: handle.clone(),
            index: 0,
        }))
        .await;
    assert_eq!(json(&r)["headings_found"], 2);
    let text = json(
        &srv.to_plain_text(Parameters(ExportInput {
            document_handle: handle,
        }))
        .await,
    )["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.contains("Overview\t1"), "{text}");
    assert!(text.contains("Details\t1"), "{text}");
}

#[tokio::test]
async fn d3_add_comment_range_marks_text_without_adding_any() {
    let (dir, srv, handle) = server_with_document().await;
    paragraph(
        &srv,
        &handle,
        0,
        "Body paragraph with Body text inside.",
        None,
    )
    .await;
    let r = srv
        .add_comment(Parameters(CommentInput {
            document_handle: handle.clone(),
            id: 1,
            author: "Reviewer".into(),
            text: "Check".into(),
        }))
        .await;
    assert_eq!(json(&r)["added"], true);
    let range = |text: &str, comment_id: u32| CommentRangeInput {
        document_handle: handle.clone(),
        paragraph_index: 0,
        comment_id,
        commented_text: text.into(),
    };
    let r = srv
        .add_comment_range(Parameters(range("Body text", 1)))
        .await;
    assert_eq!(json(&r)["added"], true, "{r}");
    let r = srv.add_comment_range(Parameters(range("missing", 1))).await;
    assert!(
        json(&r)["error"]
            .as_str()
            .unwrap()
            .contains("does not occur"),
        "{r}"
    );
    let r = srv.add_comment_range(Parameters(range("Body", 9))).await;
    assert!(
        json(&r)["error"].as_str().unwrap().contains("no comment"),
        "{r}"
    );
    let r = srv
        .add_comment(Parameters(CommentInput {
            document_handle: handle.clone(),
            id: 1,
            author: "Reviewer".into(),
            text: "Again".into(),
        }))
        .await;
    assert!(
        json(&r)["error"].as_str().unwrap().contains("already used"),
        "{r}"
    );

    let r = srv
        .read_paragraph(Parameters(ReadParaInput {
            document_handle: handle.clone(),
            index: 0,
        }))
        .await;
    assert_eq!(json(&r)["text"], "Body paragraph with Body text inside.");
    srv.save_document(Parameters(SaveInput {
        document_handle: handle,
        output_path: "d3.docx".into(),
        overwrite: None,
    }))
    .await;
    let body = part(&dir.path().join("d3.docx"), "word/document.xml");
    assert_eq!(body.matches("Body text").count(), 1, "{body}");
    assert!(body.contains("commentReference"), "{body}");
}

#[tokio::test]
async fn d4_d9_d10_images_keep_their_aspect_ratio_and_alt_text() {
    let (dir, srv, handle) = server_with_document().await;
    std::fs::write(dir.path().join("chart.png"), png_640x400()).unwrap();
    std::fs::write(dir.path().join("fake.png"), b"just text").unwrap();

    let r = srv
        .add_image(Parameters(image_input(
            &handle,
            "chart.png",
            Some(3.0),
            None,
        )))
        .await;
    let r = json(&r);
    assert_eq!(
        (r["width"].as_f64(), r["height"].as_f64()),
        (Some(3.0), Some(1.875))
    );
    let r = json(
        &srv.add_image(Parameters(image_input(
            &handle,
            "chart.png",
            None,
            Some(1.0),
        )))
        .await,
    );
    assert_eq!(
        (r["width"].as_f64(), r["height"].as_f64()),
        (Some(1.6), Some(1.0))
    );
    let r = json(
        &srv.add_image(Parameters(image_input(&handle, "chart.png", None, None)))
            .await,
    );
    // 640 px at 96 per inch is 6.667 in, more than the 6.5 in text width.
    assert_eq!(
        (r["width"].as_f64(), r["height"].as_f64()),
        (Some(6.5), Some(4.063))
    );
    let r = srv
        .add_image(Parameters(image_input(&handle, "fake.png", None, None)))
        .await;
    assert!(
        json(&r)["error"].as_str().unwrap().contains("not a PNG"),
        "{r}"
    );
    let r = srv
        .add_image(Parameters(image_input(
            &handle,
            "chart.png",
            Some(0.0),
            None,
        )))
        .await;
    assert!(json(&r)["error"].is_string(), "{r}");

    let mut with_alt = image_input(&handle, "chart.png", Some(2.0), None);
    with_alt.alt_text = Some("Quarterly revenue chart".into());
    srv.add_image(Parameters(with_alt)).await;
    srv.save_document(Parameters(SaveInput {
        document_handle: handle,
        output_path: "d4.docx".into(),
        overwrite: None,
    }))
    .await;
    let body = part(&dir.path().join("d4.docx"), "word/document.xml");
    assert!(
        body.contains(r#"descr="Quarterly revenue chart""#),
        "{body}"
    );
    assert!(body.contains(r#"cx="2743200" cy="1714500""#), "{body}");
}

#[tokio::test]
async fn d6_outline_nests_lower_headings_under_higher_ones() {
    let (_dir, srv, handle) = server_with_document().await;
    paragraph(&srv, &handle, 0, "Part", Some("Heading1")).await;
    paragraph(&srv, &handle, 1, "Chapter", Some("Heading2")).await;
    paragraph(&srv, &handle, 2, "Section", Some("Heading3")).await;
    let r = json(
        &srv.document_outline(Parameters(HandleInput {
            document_handle: handle,
        }))
        .await,
    );
    assert_eq!(
        r["outline"],
        serde_json::json!([{"level": 1, "text": "Part", "children": [
            {"level": 2, "text": "Chapter", "children": [
                {"level": 3, "text": "Section", "children": []}
            ]}
        ]}])
    );
}

#[tokio::test]
async fn d7_d8_create_document_sets_the_title_and_refuses_unknown_formats() {
    let (_dir, srv, _) = server_with_document().await;
    let r = srv
        .create_document(Parameters(CreateInput {
            title: Some("Annual Report".into()),
            format: Some("business:report".into()),
            data: None,
        }))
        .await;
    let handle = json(&r)["handle"].as_str().expect("handle").to_string();
    let r = json(
        &srv.get_metadata(Parameters(HandleInput {
            document_handle: handle,
        }))
        .await,
    );
    assert_eq!(r["title"], "Annual Report", "{r}");
    for format in ["business:nonexistent", "kdp:typo", "Business:Invoice"] {
        let r = srv
            .create_document(Parameters(CreateInput {
                title: None,
                format: Some(format.into()),
                data: None,
            }))
            .await;
        assert!(
            json(&r)["error"]
                .as_str()
                .unwrap()
                .contains("unknown format"),
            "{r}"
        );
    }
}

#[tokio::test]
async fn d12_render_page_returns_the_image_when_no_output_path_is_given() {
    let (dir, srv, handle) = server_with_document().await;
    paragraph(&srv, &handle, 0, "A page to look at", None).await;
    let render = |output_path: Option<&str>| RenderPageInput {
        document_handle: handle.clone(),
        page_index: 0,
        dpi: Some(30.0),
        output_path: output_path.map(str::to_string),
        overwrite: None,
    };

    let inline = srv.render_page(Parameters(render(None))).await;
    assert_eq!(inline.is_error, Some(false));
    let summary = json(&inline.content[0].as_text().expect("summary text").text);
    let image = inline.content[1].as_image().expect("image content");
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .expect("base64 image");
    assert_eq!(image.mime_type, "image/png");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(summary["bytes"].as_u64(), Some(png.len() as u64));
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "no file is written"
    );

    let file = srv.render_page(Parameters(render(Some("page.png")))).await;
    let written = json(&file.content[0].as_text().expect("result text").text);
    assert_eq!(written["replaced_existing"], false);
    assert!(dir.path().join("page.png").is_file());
}
