#[cfg(test)]
mod tests {
    use open_pencil_graph::{
        Blur, BoxShadow, ComponentPropertyType, ComponentPropertyValue, DataValue, Effect,
        GradientStop, ImagePaint, ImageScaleMode, LetterCase, Point, Stroke, TextDecoration,
        TextRun, VariableType, VariableValue,
    };
    use open_pencil_graph::{
        Color, Document, DocumentKind, LayoutMode, NodeKind, Paint, PaintKind, SizingMode,
        TextAlign, Transform,
    };
    use open_pencil_io::{
        DocumentFormat, IoError, IoLimits, export_css, export_css_with_limits, export_html,
        export_html_document, export_html_document_with_limits, export_html_with_limits,
        export_jsx, export_jsx_with_limits, export_tailwind, export_tailwind_jsx, from_html,
        html_to_document, html_to_document_with_css, html_to_document_with_limits, import_html,
        jsx_to_document, jsx_to_document_with_limits, read_document, read_document_with_format,
        read_html_bytes, read_html_document_bytes, tailwind_html_to_document,
        tailwind_jsx_to_document, write_document_as,
    };

    fn sample_document() -> Document {
        let mut document = Document::new_named(DocumentKind::Design, "Card");
        let page = document.default_page().unwrap();
        {
            let mut tx = document.transaction();
            tx.rename(page, "Screens").unwrap();
            let card = tx.create_node(Some(page), NodeKind::Frame, "Card").unwrap();
            tx.set_transform(card, Transform::new(10.0, 20.0, 320.0, 180.0))
                .unwrap();
            tx.set_layout(
                card,
                open_pencil_graph::AutoLayout {
                    mode: LayoutMode::Vertical,
                    gap: 12.0,
                    padding: open_pencil_graph::Padding::uniform(24.0),
                    horizontal_sizing: SizingMode::Fixed,
                    vertical_sizing: SizingMode::Hug,
                    ..open_pencil_graph::AutoLayout::default()
                },
            )
            .unwrap();
            tx.set_fills(card, vec![Paint::solid(Color::from_rgb8(255, 255, 255))])
                .unwrap();
            tx.set_corner_radius(card, open_pencil_graph::CornerRadii::uniform(16.0))
                .unwrap();
            let title = tx.create_node(Some(card), NodeKind::Text, "Title").unwrap();
            tx.set_transform(title, Transform::new(0.0, 0.0, 272.0, 32.0))
                .unwrap();
            tx.set_fills(title, vec![Paint::solid(Color::from_rgb8(17, 24, 39))])
                .unwrap();
            tx.set_text(
                title,
                open_pencil_graph::TextPayload {
                    content: "OpenPencil".into(),
                    font_family: "Inter".into(),
                    font_size: 24.0,
                    font_weight: 700,
                    align: TextAlign::Left,
                    ..open_pencil_graph::TextPayload::default()
                },
            )
            .unwrap();
            let body = tx.create_node(Some(card), NodeKind::Text, "Body").unwrap();
            tx.set_transform(body, Transform::new(0.0, 44.0, 272.0, 24.0))
                .unwrap();
            tx.set_text_content(body, "Design with code-shaped CSS.")
                .unwrap();
            tx.commit().unwrap();
        }
        document.validate().unwrap();
        document
    }

    fn find<'a>(document: &'a Document, name: &str) -> &'a open_pencil_graph::Node {
        document
            .nodes()
            .find(|node| node.name.as_str() == name)
            .unwrap_or_else(|| panic!("node {name} is missing"))
    }

    #[test]
    fn exports_html_css_tailwind_and_jsx() {
        let document = sample_document();
        let html = export_html(&document).unwrap();
        assert!(html.contains("OpenPencil"));
        assert!(html.contains("style=\""));
        assert!(html.contains("data-name=\"Card\""));

        let css = export_css(&document).unwrap();
        assert!(css.contains(".layer-"));
        assert!(css.contains("background-color: #ffffff"));

        let tailwind = export_tailwind(&document).unwrap();
        assert!(tailwind.contains("bg-white"));
        assert!(tailwind.contains("p-6"));
        assert!(tailwind.contains("gap-3"));

        let jsx = export_jsx(&document).unwrap();
        assert!(jsx.contains("export default function Design()"));
        assert!(jsx.contains("OpenPencil"));

        let standalone = export_html_document(&document).unwrap();
        assert!(standalone.starts_with("<!DOCTYPE html>"));
        assert!(standalone.contains("<style>"));
        assert!(standalone.contains("<title>Card</title>"));
    }

    #[test]
    fn reads_html_and_css_into_editable_layers() {
        let html = r##"<!doctype html>
    <html><head><style>
      .card { display: flex; flex-direction: column; gap: 12px; width: 320px;
        padding: 24px; background: #ffffff; border: 1px solid #e5e7eb;
        border-radius: 16px; box-shadow: 0 10px 15px rgba(0, 0, 0, 0.2); }
      .title { font-size: 24px; font-weight: 700; color: #111827; }
    </style></head>
    <body><article class="card"><h1 class="title">OpenPencil</h1><p>Body copy</p></article></body></html>"##;
        let document = html_to_document(html).unwrap();
        document.validate().unwrap();
        let page = document.default_page().unwrap();
        let root_id = document.children(page).unwrap()[0];
        let card = document.get(root_id).unwrap();
        assert_eq!(card.kind, NodeKind::Frame);
        assert_eq!(card.name, "card");
        assert_eq!(card.layout.mode, LayoutMode::Vertical);
        assert_eq!(card.layout.gap, 12.0);
        assert_eq!(card.layout.padding.left, 24.0);
        assert_eq!(card.transform.width, 370.0);
        assert!((card.corner_radius.top_left - 16.0).abs() < 0.01);
        assert_eq!(card.strokes.len(), 1);
        assert_eq!(card.strokes[0].weight, 1.0);
        assert_eq!(card.effects.len(), 1);

        let title = find(&document, "OpenPencil");
        assert_eq!(title.kind, NodeKind::Text);
        assert_eq!(
            title.text.as_deref().unwrap().content.as_ref(),
            "OpenPencil"
        );
        assert_eq!(title.text.as_deref().unwrap().font_size, 24.0);
        assert_eq!(title.text.as_deref().unwrap().font_weight, 700);
        assert!(matches!(
            title.fills.first().map(|paint| &paint.kind),
            Some(PaintKind::Solid(_))
        ));
    }

    #[test]
    fn reads_html_with_external_css_and_tailwind_classes() {
        let html = r#"<div class="card">Hello</div>"#;
        let css = ".card { width: 200px; height: 80px; padding: 16px; background-color: #ff0000; }";
        let document = html_to_document_with_css(html, css).unwrap();
        let card = find(&document, "card");
        assert_eq!(card.kind, NodeKind::Frame);
        assert_eq!(card.transform.width, 232.0);
        assert_eq!(card.layout.padding.top, 16.0);

        let classes = vec![String::from(
            "flex flex-col gap-3 w-80 p-6 rounded-xl bg-white",
        )];
        let tailwind = tailwind_html_to_document(
        r#"<article class="flex flex-col gap-3 w-80 p-6 rounded-xl bg-white"><h1>OpenPencil</h1></article>"#,
        &classes,
    )
    .unwrap();
        let article = find(
            &tailwind,
            "flex flex-col gap-3 w-80 p-6 rounded-xl bg-white",
        );
        assert_eq!(article.layout.mode, LayoutMode::Vertical);
        assert_eq!(article.layout.gap, 12.0);
        assert_eq!(article.layout.padding.left, 24.0);
        assert_eq!(article.transform.width, 320.0);
        assert!((article.corner_radius.top_left - 12.0).abs() < 0.01);
    }

    #[test]
    fn imports_tailwind_arbitrary_values_and_grid_absolute_layout() {
        let classes = vec![String::from(
            "flex gap-[10px] p-[12px] w-[200px] h-[40px] bg-[#ff0000] rounded-[6px] text-[#00ff00]",
        )];
        let document = tailwind_html_to_document(
            r#"<div class="flex gap-[10px] p-[12px] w-[200px] h-[40px] bg-[#ff0000] rounded-[6px] text-[#00ff00]">X</div>"#,
            &classes,
        )
        .unwrap();
        let boxed = find(
            &document,
            "flex gap-[10px] p-[12px] w-[200px] h-[40px] bg-[#ff0000] rounded-[6px] text-[#00ff00]",
        );
        assert_eq!(boxed.kind, NodeKind::Frame);
        assert_eq!(boxed.layout.mode, LayoutMode::Horizontal);
        assert!((boxed.layout.gap - 10.0).abs() < 0.01);
        assert!((boxed.layout.padding.left - 12.0).abs() < 0.01);
        assert!((boxed.transform.width - 200.0).abs() < 0.5);
        assert!((boxed.transform.height - 40.0).abs() < 0.5);
        assert!((boxed.corner_radius.top_left - 6.0).abs() < 0.01);
        assert!(matches!(
            boxed.fills.first().map(|paint| &paint.kind),
            Some(PaintKind::Solid(color)) if color.r > 0.99 && color.g < 0.01 && color.b < 0.01
        ));
        let label = document
            .nodes()
            .find(|node| node.kind == NodeKind::Text && node.name == "X")
            .unwrap();
        assert!(matches!(
            label.fills.first().map(|paint| &paint.kind),
            Some(PaintKind::Solid(color)) if color.g > 0.99 && color.r < 0.01
        ));

        let html = r##"<style>
          #grid { display: grid; grid-template-columns: repeat(2, 1fr); gap: 8px 16px; width: 200px; padding: 4px; }
          #space { display: flex; flex-direction: row; align-items: center; justify-content: space-between; gap: 10px; padding: 5px; width: 100px; height: 50px; }
        </style>
        <div style="position: relative; width: 300px; height: 200px">
          <div id="abs" style="position: absolute; left: 40px; top: 30px; width: 50px; height: 20px; background: #00ff00"></div>
          <div id="grid"><div id="cellA">A</div><div id="cellB">B</div></div>
          <div id="space"><span id="one">A</span><span id="two">B</span></div>
        </div>"##;
        let layout_doc = html_to_document(html).unwrap();
        let absolute = find(&layout_doc, "abs");
        assert!((absolute.transform.x - 40.0).abs() < 0.5);
        assert!((absolute.transform.y - 30.0).abs() < 0.5);
        let grid = find(&layout_doc, "grid");
        assert_eq!(grid.layout.mode, LayoutMode::Grid);
        assert_eq!(grid.layout.grid_columns, 2);
        assert!((grid.layout.row_gap - 8.0).abs() < 0.01);
        assert!((grid.layout.column_gap - 16.0).abs() < 0.01);
        assert!((grid.layout.padding.left - 4.0).abs() < 0.01);
        let space = find(&layout_doc, "space");
        assert_eq!(space.layout.mode, LayoutMode::Horizontal);
        assert_eq!(
            space.layout.primary_align,
            open_pencil_graph::PrimaryAxisAlign::SpaceBetween
        );
        assert_eq!(
            space.layout.counter_align,
            open_pencil_graph::CounterAxisAlign::Center
        );
        assert!((space.layout.gap - 10.0).abs() < 0.01);
        assert!((space.layout.padding.top - 5.0).abs() < 0.01);
    }

    #[test]
    fn reads_jsx_and_html_format_round_trip() {
        let jsx = r##"<article class="card" style={{ width: "320px", padding: 24, backgroundColor: "#ffffff" }}><h1 style={{ fontSize: 24, fontWeight: 700 }}>OpenPencil</h1></article>"##;
        let document = jsx_to_document(jsx).unwrap();
        let card = find(&document, "card");
        assert_eq!(card.kind, NodeKind::Frame);
        assert_eq!(card.transform.width, 368.0);
        assert_eq!(card.layout.padding.left, 24.0);

        let sample = sample_document();
        let standalone = export_html_document(&sample).unwrap();
        assert_eq!(
            DocumentFormat::detect(standalone.as_bytes()),
            DocumentFormat::Html
        );
        let imported = read_html_bytes(standalone.as_bytes()).unwrap();
        assert!(imported.node_count() >= 3);
        let explicit =
            read_document_with_format(standalone.as_bytes(), DocumentFormat::Html).unwrap();
        assert_eq!(explicit.node_count(), imported.node_count());
        let auto = read_document(standalone.as_bytes()).unwrap();
        assert_eq!(auto.node_count(), imported.node_count());
        let bytes = write_document_as(&sample, DocumentFormat::Html).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("OpenPencil"));
    }

    #[test]
    fn html_import_reports_limits_and_errors() {
        let empty = html_to_document("   ").unwrap_err();
        assert!(empty.to_string().contains("empty"));

        let limits = IoLimits {
            max_string_bytes: 16,
            ..IoLimits::default()
        };
        let error = open_pencil_io::read_html_bytes_with_limits(
            b"<html><body><div>too long text content</div></body></html>",
            &limits,
        )
        .unwrap_err();
        assert!(matches!(
            error,
            open_pencil_io::IoError::LimitExceeded { .. }
        ));

        let malformed = jsx_to_document("<div><span></div>");
        assert!(malformed.is_err());
    }

    #[test]
    fn imports_rich_text_gradients_and_images() {
        let html = r##"<div style="width: 300px">
      <p style="font-size: 16px">Hello <strong>bold</strong> and <em style="color: #ff0000">red</em></p>
      <div id="gradient" style="width: 200px; height: 80px; background: linear-gradient(90deg, #ff0000 0%, #0000ff 100%)"></div>
      <img id="photo" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" style="width: 20px; height: 20px" />
    </div>"##;
        let document = html_to_document(html).unwrap();
        document.validate().unwrap();
        let paragraph = document
            .nodes()
            .find(|node| {
                node.kind == NodeKind::Text
                    && node
                        .text
                        .as_deref()
                        .is_some_and(|text| text.content.starts_with("Hello"))
            })
            .unwrap();
        let payload = paragraph.text.as_deref().unwrap();
        assert_eq!(payload.content.as_ref(), "Hello bold and red");
        assert!(payload.runs.iter().any(|run| run.font_weight == Some(700)));
        assert!(payload.runs.iter().any(|run| run.color.is_some()));

        let gradient = find(&document, "gradient");
        assert!(matches!(
            gradient.fills.first().map(|paint| &paint.kind),
            Some(PaintKind::LinearGradient { stops, .. }) if stops.len() == 2
        ));

        let photo = find(&document, "photo");
        assert_eq!(photo.kind, NodeKind::Rectangle);
        assert!(matches!(
            photo.fills.first().map(|paint| &paint.kind),
            Some(PaintKind::Image(_))
        ));
    }

    #[test]
    fn expands_jsx_components_and_detects_html_fragments() {
        let jsx = r##"export function Card() {
            return (<article class="card"><h1>OpenPencil</h1></article>)
        }
        export default function Design() {
            return (<><Card /></>)
        }"##;
        let document = jsx_to_document(jsx).unwrap();
        find(&document, "OpenPencil");
        assert!(document.nodes().any(|node| node.name.as_str() == "card"));

        let fragment = b"<div style=\"padding: 8px\">Hello</div>";
        let automatic = read_document(fragment).unwrap();
        assert!(automatic.nodes().any(|node| node.kind == NodeKind::Text));
    }

    #[test]
    fn exports_escape_markup_variables_and_limits() {
        let mut document = Document::new_named(DocumentKind::Design, "Esc <Title>");
        let page = document.default_page().unwrap();
        let card = {
            let mut tx = document.transaction();
            let card = tx
                .create_node(Some(page), NodeKind::Frame, "Bad </div><script>")
                .unwrap();
            tx.set_transform(card, Transform::new(0.0, 0.0, 100.0, 50.0))
                .unwrap();
            tx.set_fills(card, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
                .unwrap();
            let text = tx.create_node(Some(page), NodeKind::Text, "Quote").unwrap();
            tx.set_transform(text, Transform::new(0.0, 60.0, 200.0, 24.0))
                .unwrap();
            tx.set_text(
                text,
                open_pencil_graph::TextPayload {
                    content: "A < B & \"quoted\"".into(),
                    font_family: "Inter</style><script>".into(),
                    ..open_pencil_graph::TextPayload::default()
                },
            )
            .unwrap();
            tx.commit().unwrap();
            card
        };
        let (collection, _) = document.create_variable_collection("Theme").unwrap();
        let mode = document
            .get_variable_collection(&collection)
            .unwrap()
            .default_mode
            .clone();
        let (brand, _) = document
            .create_variable(&collection, "Brand/Blue", VariableType::Color)
            .unwrap();
        document
            .set_variable_value(
                &brand,
                &mode,
                VariableValue::Color(Color::from_rgb8(0x12, 0x34, 0x56)),
            )
            .unwrap();
        document
            .bind_variable(card, "fills.0.color", &brand)
            .unwrap();

        let html = export_html(&document).unwrap();
        assert!(html.contains("data-name=\"Bad &lt;/div&gt;&lt;script&gt;\""));
        assert!(html.contains("A &lt; B &amp; \"quoted\""));
        assert!(!html.contains("<script"));

        let standalone = export_html_document(&document).unwrap();
        assert!(!standalone.contains("</style><script>"));
        assert!(standalone.contains("<\\/style>"));

        let css = export_css(&document).unwrap();
        assert!(css.contains(":root"));
        assert!(css.contains("--brand-blue: #123456"));
        assert!(css.contains("background-color: var(--brand-blue)"));

        let tailwind = export_tailwind(&document).unwrap();
        assert!(tailwind.contains("bg-[var(--brand-blue)]"));

        let tailwind_jsx = export_tailwind_jsx(&document).unwrap();
        assert!(tailwind_jsx.contains("export default function Design()"));
        assert!(tailwind_jsx.contains("bg-[var(--brand-blue)]"));
        assert!(tailwind_jsx.contains("className=\"layer-"));

        let jsx = export_jsx(&document).unwrap();
        assert!(jsx.contains("data-name=\"Bad &lt;/div&gt;&lt;script&gt;\""));
        assert!(jsx.contains("A < B & \\\"quoted\\\""));
        assert!(!jsx.contains("data-name=\"Bad </div>"));
        assert_eq!(DocumentFormat::detect(jsx.as_bytes()), DocumentFormat::Jsx);
        let as_jsx = write_document_as(&document, DocumentFormat::Jsx).unwrap();
        assert!(String::from_utf8_lossy(&as_jsx).contains("export default function"));

        let output_limit = IoLimits {
            max_output_bytes: 16,
            ..IoLimits::default()
        };
        assert!(matches!(
            export_html_with_limits(&document, &output_limit),
            Err(IoError::OutputTooLarge { .. })
        ));
        assert!(matches!(
            export_html_document_with_limits(&document, &output_limit),
            Err(IoError::OutputTooLarge { .. })
        ));
        assert!(matches!(
            export_jsx_with_limits(&document, &output_limit),
            Err(IoError::OutputTooLarge { .. })
        ));
        let node_limit = IoLimits {
            max_nodes: 1,
            ..IoLimits::default()
        };
        assert!(matches!(
            export_html_with_limits(&document, &node_limit),
            Err(IoError::LimitExceeded { kind: "nodes", .. })
        ));
        let string_limit = IoLimits {
            max_string_bytes: 4,
            ..IoLimits::default()
        };
        assert!(matches!(
            export_jsx_with_limits(&document, &string_limit),
            Err(IoError::LimitExceeded {
                kind: "string bytes",
                ..
            })
        ));
        let css_limit = IoLimits {
            max_output_bytes: 16,
            ..IoLimits::default()
        };
        assert!(matches!(
            export_css_with_limits(&document, &css_limit),
            Err(IoError::OutputTooLarge { .. })
        ));
    }

    #[test]
    fn imports_rotation_line_height_tables_and_lists() {
        let html = r##"<!doctype html>
    <html><head><style>
      .rot { width: 80px; height: 40px; transform: rotate(15deg); background: #00ff00; }
      .title { width: 200px; font-size: 20px; line-height: 1.5; color: #111827; }
    </style></head>
    <body>
      <div id="rot" class="rot"></div>
      <p id="lh" class="title">Line height</p>
      <table id="tbl"><tr><td id="cell1">A</td><td id="cell2">B</td></tr></table>
      <ul id="list"><li id="item1">One</li><li id="item2">Two</li></ul>
    </body></html>"##;
        let document = html_to_document(html).unwrap();
        document.validate().unwrap();
        let rot = find(&document, "rot");
        assert!((rot.transform.rotation - 15.0).abs() < 0.5);
        let line = document
            .nodes()
            .find(|node| {
                node.kind == NodeKind::Text
                    && node
                        .text
                        .as_deref()
                        .is_some_and(|text| text.content.as_ref() == "Line height")
            })
            .unwrap();
        let line_height = line.text.as_deref().unwrap().line_height.unwrap();
        assert!((line_height - 30.0).abs() < 0.01);
        let table = find(&document, "tbl");
        assert_eq!(table.kind, NodeKind::Frame);
        assert_eq!(table.layout.mode, LayoutMode::Vertical);
        let row = document
            .nodes()
            .find(|node| node.kind == NodeKind::Frame && node.name == "tr")
            .unwrap();
        assert_eq!(row.layout.mode, LayoutMode::Horizontal);
        assert_eq!(find(&document, "cell1").kind, NodeKind::Frame);
        assert_eq!(find(&document, "list").layout.mode, LayoutMode::Vertical);
        assert_eq!(find(&document, "item1").kind, NodeKind::Frame);
        assert!(document.nodes().any(|node| {
            node.kind == NodeKind::Text
                && node
                    .text
                    .as_deref()
                    .is_some_and(|text| text.content.as_ref() == "One")
        }));
        let break_only = html_to_document("<p><br></p>").unwrap();
        break_only.validate().unwrap();
    }

    #[test]
    fn round_trip_preserves_names_text_geometry_and_aliases() {
        let sample = sample_document();
        let standalone = export_html_document(&sample).unwrap();
        let imported = read_html_document_bytes(standalone.as_bytes()).unwrap();
        imported.validate().unwrap();
        let card = find(&imported, "Card");
        assert_eq!(card.kind, NodeKind::Frame);
        assert!((card.transform.x - 10.0).abs() < 0.5);
        assert!((card.transform.y - 20.0).abs() < 0.5);
        assert!((card.transform.width - 320.0).abs() < 0.5);
        assert!((card.transform.height - 180.0).abs() < 0.5);
        let title = find(&imported, "Title");
        assert_eq!(title.kind, NodeKind::Text);
        assert_eq!(
            title.text.as_deref().unwrap().content.as_ref(),
            "OpenPencil"
        );
        assert_eq!(
            import_html(&standalone).unwrap().node_count(),
            imported.node_count()
        );
        assert_eq!(
            from_html(&standalone).unwrap().node_count(),
            imported.node_count()
        );
    }

    #[test]
    fn jsx_supports_function_components_tailwind_and_malformed_errors() {
        let jsx = r##"function Badge() { return (<span className="badge" style={{ padding: 8, backgroundColor: "#ff0000" }}>New</span>) }
        export default function Design() { return (<><Badge /></>) }"##;
        let document = jsx_to_document(jsx).unwrap();
        let badge = find(&document, "badge");
        assert_eq!(badge.kind, NodeKind::Frame);
        assert_eq!(badge.layout.padding.top, 8.0);
        assert!(matches!(
            badge.fills.first().map(|paint| &paint.kind),
            Some(PaintKind::Solid(color)) if (color.r - 1.0).abs() < 0.01
        ));
        assert!(document.nodes().any(|node| {
            node.kind == NodeKind::Text
                && node
                    .text
                    .as_deref()
                    .is_some_and(|text| text.content.as_ref() == "New")
        }));

        let classes = vec![String::from("flex gap-3 p-4 bg-white")];
        let tailwind = tailwind_jsx_to_document(
            r#"<div className="flex gap-3 p-4 bg-white">Hi</div>"#,
            &classes,
        )
        .unwrap();
        let row = find(&tailwind, "flex gap-3 p-4 bg-white");
        assert_eq!(row.layout.mode, LayoutMode::Horizontal);
        assert_eq!(row.layout.gap, 12.0);
        assert_eq!(row.layout.padding.left, 16.0);

        assert_eq!(
            DocumentFormat::from_extension("tsx"),
            Some(DocumentFormat::Jsx)
        );
        assert!(jsx_to_document("  ").is_err());
        assert!(jsx_to_document("<div><span></span>").is_err());
        assert!(matches!(
            open_pencil_io::read_jsx_bytes(&[0xff]),
            Err(IoError::InvalidJsx(_))
        ));
    }

    #[test]
    fn html_import_reports_input_depth_and_image_errors() {
        let tiny_input = IoLimits {
            max_input_bytes: 4,
            ..IoLimits::default()
        };
        assert!(matches!(
            html_to_document_with_limits("<div></div>", &tiny_input),
            Err(IoError::InputTooLarge { .. })
        ));
        assert!(matches!(
            jsx_to_document_with_limits("<div></div>", &tiny_input),
            Err(IoError::InputTooLarge { .. })
        ));
        let depth = IoLimits {
            max_depth: 2,
            ..IoLimits::default()
        };
        assert!(matches!(
            html_to_document_with_limits(
                "<div><div><div><div>deep</div></div></div></div>",
                &depth,
            ),
            Err(IoError::LimitExceeded { kind: "depth", .. })
        ));
        assert!(matches!(
            html_to_document(r#"<img id="bad" src="data:image/png;base64,AAAA">"#),
            Err(IoError::InvalidHtml(_))
        ));
    }

    #[test]
    fn exports_rich_document_shapes_runs_components_and_effects() {
        let tiny_png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let mut document = Document::new_named(DocumentKind::Design, "Rich");
        let page = document.default_page().unwrap();
        let (component, label) = {
            let mut tx = document.transaction();
            let card = tx.create_node(Some(page), NodeKind::Frame, "Card").unwrap();
            tx.set_transform(card, Transform::new(0.0, 0.0, 200.0, 120.0))
                .unwrap();
            tx.set_corner_radius(card, open_pencil_graph::CornerRadii::uniform(12.0))
                .unwrap();
            tx.set_strokes(card, vec![Stroke::solid(Color::from_rgb8(0, 0, 0), 1.0)])
                .unwrap();
            tx.set_effects(
                card,
                vec![
                    Effect::DropShadow(BoxShadow {
                        color: Color::new(0.0, 0.0, 0.0, 0.25),
                        offset: Point::new(2.0, 4.0),
                        blur: 10.0,
                        spread: 0.0,
                        visible: true,
                    }),
                    Effect::LayerBlur(Blur {
                        radius: 4.0,
                        visible: true,
                    }),
                ],
            )
            .unwrap();

            let gradient = tx
                .create_node(Some(card), NodeKind::Rectangle, "Gradient")
                .unwrap();
            tx.set_transform(gradient, Transform::new(10.0, 10.0, 80.0, 40.0))
                .unwrap();
            tx.set_fills(
                gradient,
                vec![Paint {
                    kind: PaintKind::LinearGradient {
                        stops: vec![
                            GradientStop {
                                position: 0.0,
                                color: Color::from_rgb8(255, 0, 0),
                            },
                            GradientStop {
                                position: 1.0,
                                color: Color::from_rgb8(0, 0, 255),
                            },
                        ],
                        from: Point::new(0.0, 10.0),
                        to: Point::new(80.0, 10.0),
                    },
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .unwrap();

            let photo = tx
                .create_node(Some(card), NodeKind::Rectangle, "Photo")
                .unwrap();
            tx.set_transform(photo, Transform::new(100.0, 10.0, 40.0, 40.0))
                .unwrap();
            tx.set_fills(
                photo,
                vec![Paint {
                    kind: PaintKind::Image(ImagePaint {
                        image_ref: tiny_png.into(),
                        scale_mode: ImageScaleMode::Fill,
                        adjustments: open_pencil_graph::ImageAdjustments::default(),
                    }),
                    opacity: 1.0,
                    visible: true,
                }],
            )
            .unwrap();

            let vector = tx
                .create_node(Some(card), NodeKind::Vector, "Shape")
                .unwrap();
            tx.set_transform(vector, Transform::new(10.0, 60.0, 20.0, 20.0))
                .unwrap();
            tx.set_fills(vector, vec![Paint::solid(Color::from_rgb8(0, 128, 0))])
                .unwrap();
            tx.set_plugin_value(
                vector,
                "svg.path",
                DataValue::String(String::from("M 0 0 L 20 20 L 0 20 Z")),
            )
            .unwrap();

            let text = tx.create_node(Some(card), NodeKind::Text, "Rich").unwrap();
            tx.set_transform(text, Transform::new(100.0, 60.0, 90.0, 24.0))
                .unwrap();
            tx.set_fills(text, vec![Paint::solid(Color::from_rgb8(17, 24, 39))])
                .unwrap();
            tx.set_text(
                text,
                open_pencil_graph::TextPayload {
                    content: "Hello World".into(),
                    font_size: 16.0,
                    line_height: Some(24.0),
                    runs: vec![TextRun {
                        start: 0,
                        end: 5,
                        font_weight: Some(700),
                        color: Some(Color::from_rgb8(255, 0, 0)),
                        decoration: Some(TextDecoration::Underline),
                        letter_case: LetterCase::Uppercase,
                        ..TextRun::default()
                    }],
                    ..open_pencil_graph::TextPayload::default()
                },
            )
            .unwrap();

            let component = tx
                .create_node(Some(page), NodeKind::Component, "Button")
                .unwrap();
            tx.set_transform(component, Transform::new(0.0, 200.0, 120.0, 40.0))
                .unwrap();
            let label = tx
                .create_node(Some(component), NodeKind::Text, "Label")
                .unwrap();
            tx.set_transform(label, Transform::new(8.0, 8.0, 100.0, 24.0))
                .unwrap();
            tx.set_text_content(label, "Click").unwrap();
            tx.commit().unwrap();
            (component, label)
        };
        let (title_prop, _) = document
            .create_component_property(
                component,
                "title",
                ComponentPropertyType::Text,
                Some(ComponentPropertyValue::Text("Default".into())),
                Some(label),
            )
            .unwrap();
        let (instance, _) = document
            .create_instance(component, page, Point::new(200.0, 200.0))
            .unwrap();
        document
            .set_instance_property_value(
                instance,
                &title_prop,
                ComponentPropertyValue::Text("Click me".into()),
            )
            .unwrap();
        document.validate().unwrap();

        let html = export_html(&document).unwrap();
        assert!(html.contains("linear-gradient("));
        assert!(html.contains("<img"));
        assert!(html.contains(tiny_png));
        assert!(html.contains("object-fit: cover"));
        assert!(html.contains("<svg"));
        assert!(html.contains("M 0 0 L 20 20 L 0 20 Z"));
        assert!(html.contains("<span style=\""));
        assert!(html.contains("text-decoration: underline"));
        assert!(html.contains("text-transform: uppercase"));
        assert!(html.contains("box-shadow:"));
        assert!(html.contains("filter: blur("));
        assert!(html.contains("border-radius: 12px"));
        assert!(html.contains("data-kind=\"component\""));
        assert!(html.contains("data-component-id="));

        let css = export_css(&document).unwrap();
        assert!(css.contains("linear-gradient("));
        assert!(css.contains("box-shadow:"));
        assert!(css.contains(".layer-"));

        let tailwind = export_tailwind(&document).unwrap();
        assert!(tailwind.contains("rounded-xl"));
        assert!(tailwind.contains("border"));
        assert!(tailwind.contains("object-cover"));
        assert!(tailwind.contains("shadow-["));
        assert!(tailwind.contains("blur-["));

        let jsx = export_jsx(&document).unwrap();
        assert!(jsx.contains("export interface ButtonProps"));
        assert!(jsx.contains("title?: string"));
        assert!(jsx.contains("export function Button"));
        assert!(jsx.contains("<Button"));
        assert!(jsx.contains("title=\"Click me\""));
        assert!(jsx.contains("<svg"));
        assert!(jsx.contains("<img"));
        assert!(jsx.contains("<span style={{"));
        assert!(jsx.contains("uppercase"));

        let tailwind_jsx = export_tailwind_jsx(&document).unwrap();
        assert!(tailwind_jsx.contains("rounded-xl"));
        assert!(tailwind_jsx.contains("<Button"));
    }
}
