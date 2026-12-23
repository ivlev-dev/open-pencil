#[cfg(test)]
mod tests {
    use std::io::Write;

    use open_pencil_fig::container::{self, write_canvas};
    use open_pencil_fig::{Compression, Document, Error, FigArchive, Kind, Limits};

    const MIB: usize = 1024 * 1024;

    fn crc(data: &[u8]) -> u32 {
        let mut crc = rawzip::Crc32::new();
        crc.update(data);
        crc.checksum()
    }

    struct ZipEntry<'a> {
        name: &'a str,
        method: rawzip::CompressionMethod,
        data: &'a [u8],
        declared: u64,
        crc: u32,
    }

    fn write_zip(entries: &[ZipEntry<'_>]) -> Vec<u8> {
        let mut output = Vec::new();
        {
            let mut writer = rawzip::ZipArchiveWriter::new(&mut output);
            for entry in entries {
                let (mut file, _config) = writer
                    .new_file(entry.name)
                    .compression_method(entry.method)
                    .start()
                    .unwrap();
                file.write_all(entry.data).unwrap();
                file.finish(rawzip::DataDescriptorOutput::new(entry.crc, entry.declared))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        output
    }

    fn valid_canvas() -> Vec<u8> {
        let schema_deflated = container::deflate_raw(&[0u8]);
        write_canvas(
            Kind::Design,
            101,
            &schema_deflated,
            &[0u8],
            Compression::Deflate,
        )
        .unwrap()
    }

    fn bare_canvas(kind: Kind, schema_deflated: &[u8], message_chunk: &[u8]) -> Vec<u8> {
        let mut canvas = Vec::new();
        canvas.extend_from_slice(kind.header());
        canvas.extend_from_slice(&101u32.to_le_bytes());
        canvas.extend_from_slice(&u32::try_from(schema_deflated.len()).unwrap().to_le_bytes());
        canvas.extend_from_slice(schema_deflated);
        canvas.extend_from_slice(&u32::try_from(message_chunk.len()).unwrap().to_le_bytes());
        canvas.extend_from_slice(message_chunk);
        canvas
    }

    fn zip_with_valid_canvas(extra: &[ZipEntry<'_>]) -> Vec<u8> {
        let canvas = valid_canvas();
        let mut entries = vec![ZipEntry {
            name: "canvas.fig",
            method: rawzip::CompressionMethod::STORE,
            data: &canvas,
            declared: u64::try_from(canvas.len()).unwrap(),
            crc: crc(&canvas),
        }];
        for entry in extra {
            entries.push(ZipEntry {
                name: entry.name,
                method: entry.method,
                data: entry.data,
                declared: entry.declared,
                crc: entry.crc,
            });
        }
        write_zip(&entries)
    }

    #[test]
    fn reads_valid_documents_with_default_limits() {
        const FILE: &[u8] = include_bytes!("../../../../tests/fixtures/circle-text.fig");
        let archive = FigArchive::read_with_limits(FILE, &Limits::default()).unwrap();
        assert_eq!(archive.kind, Kind::Design);
        assert!(!archive.message.is_empty());
        let document = Document::open_with_limits(FILE, &Limits::default()).unwrap();
        assert!(!document.index.pages.is_empty());
    }

    #[test]
    fn refuses_declared_oversized_entries_before_inflation() {
        let compressed = container::deflate_raw(&vec![0u8; 4096]);
        let zip = zip_with_valid_canvas(&[ZipEntry {
            name: "images/bomb.bin",
            method: rawzip::CompressionMethod::DEFLATE,
            data: &compressed,
            declared: 1u64 << 40,
            crc: 0,
        }]);
        assert_eq!(FigArchive::read(&zip).unwrap_err(), Error::TooLarge);

        let zip = zip_with_valid_canvas(&[ZipEntry {
            name: "thumbnail.png",
            method: rawzip::CompressionMethod::DEFLATE,
            data: &compressed,
            declared: u64::try_from(Limits::default().max_thumbnail_bytes + 1).unwrap(),
            crc: 0,
        }]);
        assert_eq!(FigArchive::read(&zip).unwrap_err(), Error::TooLarge);
    }

    #[test]
    fn refuses_entries_that_inflate_past_their_declared_size() {
        let bomb = container::deflate_raw(&vec![0u8; MIB]);
        let zip = zip_with_valid_canvas(&[ZipEntry {
            name: "images/bomb.bin",
            method: rawzip::CompressionMethod::DEFLATE,
            data: &bomb,
            declared: 16,
            crc: 0,
        }]);
        assert_eq!(FigArchive::read(&zip).unwrap_err(), Error::TooLarge);
    }

    #[test]
    fn refuses_archives_with_too_many_entries() {
        let extra: Vec<String> = (0..17).map(|index| format!("images/{index}")).collect();
        let empty: [u8; 0] = [];
        let entries: Vec<ZipEntry<'_>> = extra
            .iter()
            .map(|name| ZipEntry {
                name,
                method: rawzip::CompressionMethod::STORE,
                data: &empty,
                declared: 0,
                crc: 0,
            })
            .collect();
        let zip = zip_with_valid_canvas(&entries);
        let limits = Limits {
            max_entries: 16,
            ..Limits::default()
        };
        assert_eq!(
            FigArchive::read_with_limits(&zip, &limits).unwrap_err(),
            Error::TooLarge
        );
        assert_eq!(
            Document::open_with_limits(&zip, &limits).err(),
            Some(Error::TooLarge)
        );
    }

    #[test]
    fn refuses_archives_past_the_total_decompressed_budget() {
        let first = vec![1u8; 2048];
        let second = vec![2u8; 2048];
        let zip = zip_with_valid_canvas(&[
            ZipEntry {
                name: "images/first.bin",
                method: rawzip::CompressionMethod::STORE,
                data: &first,
                declared: u64::try_from(first.len()).unwrap(),
                crc: crc(&first),
            },
            ZipEntry {
                name: "images/second.bin",
                method: rawzip::CompressionMethod::STORE,
                data: &second,
                declared: u64::try_from(second.len()).unwrap(),
                crc: crc(&second),
            },
        ]);
        let limits = Limits {
            max_total_bytes: 4096,
            ..Limits::default()
        };
        assert_eq!(
            FigArchive::read_with_limits(&zip, &limits).unwrap_err(),
            Error::TooLarge
        );
    }

    #[test]
    fn refuses_overlapping_zip_entries() {
        let canvas = valid_canvas();
        let other = b"x";
        let mut zip = write_zip(&[
            ZipEntry {
                name: "canvas.fig",
                method: rawzip::CompressionMethod::STORE,
                data: &canvas,
                declared: u64::try_from(canvas.len()).unwrap(),
                crc: crc(&canvas),
            },
            ZipEntry {
                name: "other",
                method: rawzip::CompressionMethod::STORE,
                data: other,
                declared: 1,
                crc: crc(other),
            },
        ]);
        let signature = [0x50, 0x4b, 0x01, 0x02];
        let positions: Vec<usize> = zip
            .windows(4)
            .enumerate()
            .filter_map(|(index, window)| (window == signature).then_some(index))
            .collect();
        assert_eq!(positions.len(), 2);
        let first_offset = u32::from_le_bytes(
            zip[positions[0] + 42..positions[0] + 46]
                .try_into()
                .unwrap(),
        );
        zip[positions[1] + 42..positions[1] + 46].copy_from_slice(&first_offset.to_le_bytes());
        assert_eq!(FigArchive::read(&zip).unwrap_err(), Error::Archive);
    }

    #[test]
    fn refuses_zstd_bombs_before_and_during_decode() {
        let schema_deflated = container::deflate_raw(&[0u8]);
        let compressed = zrip_encode::compress(&vec![0u8; MIB], 1).unwrap();
        let canvas = bare_canvas(Kind::Design, &schema_deflated, &compressed);
        let limits = Limits {
            max_message_bytes: 1024,
            ..Limits::default()
        };
        assert_eq!(
            container::read_canvas_with_limits(&canvas, &limits).err(),
            Some(Error::TooLarge)
        );

        let unknown_size_frame = [0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x00, 0x03, 0x20, 0x00, 0x00];
        let canvas = bare_canvas(Kind::Design, &schema_deflated, &unknown_size_frame);
        let limits = Limits {
            max_message_bytes: 100,
            ..Limits::default()
        };
        assert_eq!(
            container::read_canvas_with_limits(&canvas, &limits).err(),
            Some(Error::TooLarge)
        );
        let limits = Limits {
            max_message_bytes: 2048,
            ..Limits::default()
        };
        let decoded = container::read_canvas_with_limits(&canvas, &limits).unwrap();
        assert_eq!(decoded.message, vec![0u8; 1024]);
    }
}
