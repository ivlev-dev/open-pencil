#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::Arc;
    use std::thread;

    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use open_pencil_text::{
        CatalogLimits, CatalogOptions, FontCatalog, FontDataLimits, FontFormat, FontRegistration,
        GenericFamily, SystemFonts, TextEngine, TextError, TextStyle, WebFont, decode_font_data,
    };
    use tempfile::tempdir;

    const INTER_TTF: &[u8] = include_bytes!("../../../packages/core/assets/Inter-SemiBold.ttf");
    const CAVEAT_WOFF2: &[u8] =
        include_bytes!("../../../packages/core/assets/CaveatVariable.woff2");
    const ROBOTO_WOFF2: &[u8] =
        include_bytes!("../../../tests/fixtures/fonts/RobotoMono-Latin-wght.woff2");
    const NOTO_CJK_OTF: &[u8] =
        include_bytes!("../../../tests/fixtures/fonts/NotoSansCJK-Test.otf");

    struct Table<'a> {
        tag: [u8; 4],
        checksum: u32,
        data: &'a [u8],
    }

    fn be_u16(bytes: &[u8], offset: usize) -> u16 {
        let slice = bytes.get(offset..offset + 2).expect("two bytes for u16");
        u16::from_be_bytes(slice.try_into().expect("u16 slice"))
    }

    fn be_u32(bytes: &[u8], offset: usize) -> u32 {
        let slice = bytes.get(offset..offset + 4).expect("four bytes for u32");
        u32::from_be_bytes(slice.try_into().expect("u32 slice"))
    }

    fn parse_tables(ttf: &[u8]) -> Vec<Table<'_>> {
        let num_tables = usize::from(be_u16(ttf, 4));
        let mut tables = Vec::with_capacity(num_tables);
        for index in 0..num_tables {
            let base = 12 + index * 16;
            let tag: [u8; 4] = ttf
                .get(base..base + 4)
                .expect("table tag")
                .try_into()
                .expect("tag bytes");
            let checksum = be_u32(ttf, base + 4);
            let offset = usize::try_from(be_u32(ttf, base + 8)).expect("table offset");
            let length = usize::try_from(be_u32(ttf, base + 12)).expect("table length");
            let data = ttf
                .get(offset..offset + length)
                .expect("table data in bounds");
            tables.push(Table {
                tag,
                checksum,
                data,
            });
        }
        tables
    }

    fn padded_length(length: usize) -> usize {
        length.saturating_add(3) & !3
    }

    fn build_woff1(ttf: &[u8]) -> Vec<u8> {
        let mut tables = parse_tables(ttf);
        tables.sort_by_key(|table| table.tag);
        let num_tables = u16::try_from(tables.len()).expect("table count");
        let directory_size = 44 + tables.len() * 20;
        let mut entries = Vec::with_capacity(tables.len());
        let mut data = Vec::new();
        let mut total_sfnt_size = 12 + tables.len() * 16;
        for table in &tables {
            total_sfnt_size += padded_length(table.data.len());
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(table.data).expect("zlib write");
            let compressed = encoder.finish().expect("zlib finish");
            let payload = if compressed.len() < table.data.len() {
                compressed
            } else {
                table.data.to_vec()
            };
            let offset =
                u32::try_from(directory_size + data.len()).expect("woff table offset fits u32");
            let compressed_length =
                u32::try_from(payload.len()).expect("woff compressed length fits u32");
            let original_length =
                u32::try_from(table.data.len()).expect("woff original length fits u32");
            entries.push((
                table.tag,
                offset,
                compressed_length,
                original_length,
                table.checksum,
            ));
            data.extend_from_slice(&payload);
            while data.len() % 4 != 0 {
                data.push(0);
            }
        }
        let total_length =
            u32::try_from(directory_size + data.len()).expect("woff length fits u32");
        let mut woff = Vec::with_capacity(directory_size + data.len());
        woff.extend_from_slice(b"wOFF");
        woff.extend_from_slice(&ttf[..4]);
        woff.extend_from_slice(&total_length.to_be_bytes());
        woff.extend_from_slice(&num_tables.to_be_bytes());
        woff.extend_from_slice(&0_u16.to_be_bytes());
        woff.extend_from_slice(
            &u32::try_from(total_sfnt_size)
                .expect("sfnt size fits u32")
                .to_be_bytes(),
        );
        woff.extend_from_slice(&1_u16.to_be_bytes());
        woff.extend_from_slice(&0_u16.to_be_bytes());
        for _ in 0..5 {
            woff.extend_from_slice(&0_u32.to_be_bytes());
        }
        for (tag, offset, compressed_length, original_length, checksum) in entries {
            woff.extend_from_slice(&tag);
            woff.extend_from_slice(&offset.to_be_bytes());
            woff.extend_from_slice(&compressed_length.to_be_bytes());
            woff.extend_from_slice(&original_length.to_be_bytes());
            woff.extend_from_slice(&checksum.to_be_bytes());
        }
        woff.extend_from_slice(&data);
        woff
    }

    fn build_ttc(ttf: &[u8]) -> Vec<u8> {
        let tables = parse_tables(ttf);
        let face_size = 12 + tables.len() * 16;
        let header_size = 20;
        let data_start = header_size + face_size * 2;
        let mut data = Vec::new();
        let mut offsets = Vec::with_capacity(tables.len());
        for table in &tables {
            offsets.push(data_start + data.len());
            data.extend_from_slice(table.data);
            while data.len() % 4 != 0 {
                data.push(0);
            }
        }
        let mut ttc = Vec::with_capacity(data_start + data.len());
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&1_u32.to_be_bytes());
        ttc.extend_from_slice(&2_u32.to_be_bytes());
        ttc.extend_from_slice(
            &u32::try_from(header_size)
                .expect("face offset")
                .to_be_bytes(),
        );
        ttc.extend_from_slice(
            &u32::try_from(header_size + face_size)
                .expect("face offset")
                .to_be_bytes(),
        );
        for _ in 0..2 {
            ttc.extend_from_slice(&ttf[..12]);
            for (index, table) in tables.iter().enumerate() {
                ttc.extend_from_slice(&table.tag);
                ttc.extend_from_slice(&table.checksum.to_be_bytes());
                ttc.extend_from_slice(
                    &u32::try_from(offsets[index])
                        .expect("table offset fits u32")
                        .to_be_bytes(),
                );
                ttc.extend_from_slice(
                    &u32::try_from(table.data.len())
                        .expect("table length fits u32")
                        .to_be_bytes(),
                );
            }
        }
        ttc.extend_from_slice(&data);
        ttc
    }

    #[test]
    fn decodes_real_woff2_fonts_and_validates() {
        let decoded = decode_font_data(CAVEAT_WOFF2, &FontDataLimits::default())
            .expect("Caveat WOFF2 decodes");
        assert_eq!(decoded.format(), FontFormat::Woff2);
        assert!(decoded.format().is_web());
        assert!(decoded.face_count() >= 1);
        assert!(
            decoded.bytes().starts_with(&[0, 1, 0, 0])
                || decoded.bytes().starts_with(b"OTTO")
                || decoded.bytes().starts_with(b"ttcf")
        );

        let web = WebFont::new("Caveat Web", CAVEAT_WOFF2).expect("valid web font");
        assert_eq!(web.family(), "Caveat Web");
        assert_eq!(web.format(), FontFormat::Woff2);
        assert_eq!(web.bytes(), decoded.bytes());
        assert_eq!(web.face_count(), decoded.face_count());

        let roboto = decode_font_data(ROBOTO_WOFF2, &FontDataLimits::default())
            .expect("Roboto Mono WOFF2 decodes");
        assert_eq!(roboto.format(), FontFormat::Woff2);
        assert!(roboto.face_count() >= 1);

        assert!(matches!(
            WebFont::new("", CAVEAT_WOFF2),
            Err(TextError::InvalidFont(_))
        ));
        assert!(matches!(
            WebFont::new("Bad", b"not a font"),
            Err(TextError::InvalidFont(_))
        ));
        assert!(matches!(
            decode_font_data(&[], &FontDataLimits::default()),
            Err(TextError::NoFontsInData)
        ));
        assert!(matches!(
            decode_font_data(b"not a font at all", &FontDataLimits::default()),
            Err(TextError::InvalidFont(_))
        ));
    }

    #[test]
    fn decodes_generated_woff_and_enforces_limits() {
        let woff = build_woff1(INTER_TTF);
        let decoded =
            decode_font_data(&woff, &FontDataLimits::default()).expect("generated WOFF decodes");
        assert_eq!(decoded.format(), FontFormat::Woff);
        assert_eq!(decoded.face_count(), 1);

        let catalog = FontCatalog::new_without_system_fonts();
        let families = catalog
            .register_web_font("Inter WOFF", &woff)
            .expect("register WOFF");
        assert!(families.iter().any(|family| family.name == "Inter WOFF"));
        let resolved = catalog
            .resolve_font("Inter WOFF", 600, false)
            .expect("resolve WOFF family");
        assert_eq!(resolved.family(), "Inter WOFF");

        let tiny_input = FontDataLimits {
            max_input_bytes: 128,
            ..FontDataLimits::default()
        };
        assert!(matches!(
            decode_font_data(CAVEAT_WOFF2, &tiny_input),
            Err(TextError::InvalidFont(_))
        ));

        let tiny_decoded = FontDataLimits {
            max_decoded_bytes: 1024,
            ..FontDataLimits::default()
        };
        assert!(matches!(
            decode_font_data(CAVEAT_WOFF2, &tiny_decoded),
            Err(TextError::InvalidFont(_))
        ));
        assert!(matches!(
            decode_font_data(&woff, &tiny_decoded),
            Err(TextError::InvalidFont(_))
        ));

        let few_tables = FontDataLimits {
            max_tables: 1,
            ..FontDataLimits::default()
        };
        assert!(matches!(
            decode_font_data(INTER_TTF, &few_tables),
            Err(TextError::InvalidFont(_))
        ));
    }

    #[test]
    fn supports_otf_and_font_collections() {
        let otf = decode_font_data(NOTO_CJK_OTF, &FontDataLimits::default())
            .expect("OpenType font decodes");
        assert_eq!(otf.format(), FontFormat::OpenType);
        assert_eq!(otf.face_count(), 1);
        let catalog = FontCatalog::new_without_system_fonts();
        assert!(
            catalog
                .register_web_font("Noto CJK Test", NOTO_CJK_OTF)
                .is_ok()
        );

        let ttc = build_ttc(INTER_TTF);
        let decoded = decode_font_data(&ttc, &FontDataLimits::default())
            .expect("TrueType collection decodes");
        assert_eq!(decoded.format(), FontFormat::Collection);
        assert_eq!(decoded.face_count(), 2);

        let catalog = FontCatalog::new_without_system_fonts();
        let families = catalog
            .register_web_font("Inter Collection", &ttc)
            .expect("collection registers");
        assert_eq!(families.iter().map(|family| family.faces).sum::<usize>(), 2);
        let family = catalog
            .family("Inter Collection")
            .expect("collection family exists");
        assert_eq!(family.faces.len(), 2);
        assert!(family.faces.iter().any(|face| face.face_index == 1));
        let resolved = catalog
            .resolve_font("Inter Collection", 400, false)
            .expect("collection resolves");
        assert!(resolved.face_index() < 2);
        assert!(!resolved.bytes().is_empty());
    }

    #[test]
    fn catalog_lists_resolves_and_falls_back() {
        let catalog = FontCatalog::new_without_system_fonts();
        let families = catalog
            .load_font_bytes(INTER_TTF, None)
            .expect("load raw TTF");
        let family_name = families
            .iter()
            .find(|family| !family.name.is_empty())
            .expect("registered family has a name")
            .name
            .clone();

        let listed = catalog.families();
        assert!(listed.iter().any(|family| family.name == family_name));
        let family = catalog.family(&family_name).expect("family metadata");
        assert!(!family.faces.is_empty());
        let face = &family.faces[0];
        assert_eq!(face.family, family_name);
        assert!((1..=1000).contains(&face.weight));
        assert!(face.face_index == 0);
        assert!(!face.variable);

        let resolved = catalog
            .resolve_font(&family_name, 600, false)
            .expect("named family resolves");
        assert_eq!(resolved.family(), family_name);
        assert!(!resolved.is_fallback());
        assert!(!resolved.bytes().is_empty());

        let fallback = catalog
            .resolve_font("Definitely Missing Font", 400, false)
            .expect("missing family falls back");
        assert!(fallback.is_fallback());
        assert!(!fallback.bytes().is_empty());

        assert_eq!(
            catalog.set_generic_families(GenericFamily::SansSerif, [family_name.as_str()]),
            vec![family_name.clone()]
        );
        assert_eq!(
            catalog.generic_families(GenericFamily::SansSerif),
            vec![family_name.clone()]
        );
        let aliases = catalog.generic_aliases();
        assert!(aliases.iter().any(|alias| {
            alias.generic == GenericFamily::SansSerif && alias.families == vec![family_name.clone()]
        }));
        let generic = catalog
            .resolve_font("sans-serif", 400, false)
            .expect("generic family resolves");
        assert_eq!(generic.family(), family_name);
        assert!(!generic.is_fallback());

        let empty = FontCatalog::new_without_system_fonts();
        assert!(empty.families().is_empty());
        assert!(empty.resolve_font("Anything", 400, false).is_none());
        assert!(
            empty
                .set_generic_families(GenericFamily::Serif, ["Missing"])
                .is_empty()
        );
    }

    #[test]
    fn catalog_adds_files_directories_and_enforces_limits() {
        let temp = tempdir().expect("tempdir");
        let font_path = temp.path().join("Inter.ttf");
        std::fs::write(&font_path, INTER_TTF).expect("write font");
        std::fs::write(temp.path().join("notes.txt"), b"ignore").expect("write notes");
        let nested = temp.path().join("nested");
        std::fs::create_dir(&nested).expect("create nested dir");
        std::fs::write(nested.join("Copy.ttf"), INTER_TTF).expect("write nested font");
        std::fs::write(nested.join("broken.ttf"), b"not a font").expect("write broken");

        let catalog = FontCatalog::new_without_system_fonts();
        let added = catalog.add_font_dir(temp.path()).expect("scan directory");
        assert_eq!(added, 2);
        let family = catalog
            .families()
            .into_iter()
            .find(|family| family.faces.len() >= 2)
            .expect("both copies merged into one family");
        assert!(catalog.resolve_font(&family.name, 400, false).is_some());

        let missing = catalog.add_font_file(temp.path().join("missing.ttf"), None);
        assert!(matches!(missing, Err(TextError::FontFileIo { .. })));
        let invalid = catalog.add_font_file(nested.join("broken.ttf"), None);
        assert!(matches!(invalid, Err(TextError::InvalidFont(_))));

        let limited = FontCatalog::with_options(CatalogOptions {
            load_system_fonts: false,
            limits: CatalogLimits {
                max_families: 1,
                ..CatalogLimits::default()
            },
        });
        limited
            .load_font_bytes(
                INTER_TTF,
                Some(&FontRegistration {
                    family_name: Some(String::from("First")),
                    ..FontRegistration::default()
                }),
            )
            .expect("first family fits");
        let second = limited.load_font_bytes(
            INTER_TTF,
            Some(&FontRegistration {
                family_name: Some(String::from("Second")),
                ..FontRegistration::default()
            }),
        );
        assert!(matches!(second, Err(TextError::FontLimitExceeded(_))));

        let face_limited = FontCatalog::with_options(CatalogOptions {
            load_system_fonts: false,
            limits: CatalogLimits {
                max_faces: 1,
                ..CatalogLimits::default()
            },
        });
        face_limited
            .load_font_bytes(INTER_TTF, None)
            .expect("first face fits");
        assert!(matches!(
            face_limited.load_font_bytes(INTER_TTF, None),
            Err(TextError::FontLimitExceeded(_))
        ));

        let data_limited = FontCatalog::with_options(CatalogOptions {
            load_system_fonts: false,
            limits: CatalogLimits {
                data: FontDataLimits {
                    max_input_bytes: 16,
                    ..FontDataLimits::default()
                },
                ..CatalogLimits::default()
            },
        });
        assert!(matches!(
            data_limited.add_font_file(&font_path, None),
            Err(TextError::InvalidFont(_))
        ));
    }

    #[test]
    fn catalog_refreshes_resets_and_is_thread_safe() {
        let temp = tempdir().expect("tempdir");
        let font_path = temp.path().join("Inter.ttf");
        std::fs::write(&font_path, INTER_TTF).expect("write font");

        let catalog = FontCatalog::new_without_system_fonts();
        let initial_generation = catalog.generation();
        catalog.add_font_dir(temp.path()).expect("scan directory");
        let family_name = catalog.families()[0].name.clone();
        assert!(catalog.generation() > initial_generation);
        let stats = catalog.stats();
        assert_eq!(stats.families, 1);
        assert!(!stats.system_fonts);

        let before_refresh = catalog.generation();
        let refreshed = catalog.refresh().expect("refresh");
        assert!(refreshed.generation > before_refresh);
        assert!(catalog.family(&family_name).is_some());

        let reset = catalog.reset();
        assert!(reset.generation > refreshed.generation);
        assert!(catalog.families().is_empty());
        assert!(catalog.resolve_font(&family_name, 400, false).is_none());

        catalog
            .add_font_file(&font_path, None)
            .expect("add font file");
        assert!(catalog.resolve_font(&family_name, 400, false).is_some());
        catalog.clear_source_cache();

        let shared = Arc::new(catalog);
        let mut handles = Vec::new();
        for _ in 0..4 {
            let worker = Arc::clone(&shared);
            let family = family_name.clone();
            handles.push(thread::spawn(move || {
                assert!(!worker.families().is_empty());
                assert!(worker.resolve_font(&family, 600, false).is_some());
                assert!(!worker.stats().system_fonts);
            }));
        }
        for handle in handles {
            handle.join().expect("thread completes");
        }
    }

    #[test]
    fn system_fonts_handle_delegates_to_catalog() {
        let system = SystemFonts::without_system_fonts();
        let families = system
            .load_font_bytes(INTER_TTF, None)
            .expect("load raw TTF");
        assert!(!families.is_empty());
        assert!(!system.families().is_empty());
        assert!(system.resolve_font("Missing", 400, false).is_some());
        assert!(system.stats().families >= 1);
        assert!(
            system
                .generic_aliases()
                .iter()
                .any(|alias| { alias.generic == GenericFamily::SansSerif })
        );
    }

    #[test]
    fn text_engine_registers_web_fonts_and_reports_errors() {
        let mut engine = TextEngine::new_without_system_fonts();
        let families = engine
            .register_web_font("Caveat Web", CAVEAT_WOFF2)
            .expect("register WOFF2");
        let family_name = families
            .iter()
            .find(|family| !family.name.is_empty())
            .expect("family name")
            .name
            .clone();
        assert!(engine.has_family(&family_name));
        let style = TextStyle::default()
            .with_family(family_name)
            .with_size(32.0);
        let layout = engine.layout("Caveat", &style, None).expect("layout");
        assert!(layout.width > 0.0);

        let raw = engine
            .register_web_font("Raw TTF", INTER_TTF)
            .expect("raw TTF accepted");
        assert!(raw.iter().any(|family| family.name == "Raw TTF"));

        let generated_woff = build_woff1(INTER_TTF);
        let woff_families = engine
            .register_web_font("Inter WOFF", &generated_woff)
            .expect("register generated WOFF");
        assert!(
            woff_families
                .iter()
                .any(|family| family.name == "Inter WOFF")
        );
        assert!(engine.load_font_bytes(INTER_TTF, None).is_ok());

        assert!(matches!(
            engine.register_web_font("Broken", b"wOF2not-a-font"),
            Err(TextError::InvalidFont(_))
        ));
        assert!(matches!(
            engine.register_web_font("", CAVEAT_WOFF2),
            Err(TextError::InvalidFont(_))
        ));
        assert!(matches!(
            engine.register_font_bytes([0_u8; 32], None),
            Err(TextError::NoFontsInData)
        ));
    }
}
