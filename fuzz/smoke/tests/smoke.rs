use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use open_pencil_acp::{
    ElicitationContent, ElicitationValue, McpServerConfig, PermissionOptionKind, Question,
    QuestionRequest, QuestionResponse, classify_mode, redact_sensitive,
};
use open_pencil_fig::{Document, FigArchive, Limits};
use open_pencil_io::{DocumentFormat, read_document_with_format};
use open_pencil_mcp::{McpConfig, McpServer};
use open_pencil_protocol::{
    CallToolResult, JsonLimits, ListToolsResult, ToolDefinition, parse_json_bounded, parse_message,
    read_ndjson_line,
};
use open_pencil_text::TextEngine;
use open_pencil_tools::ToolRegistry;
use serde_json::Value;

const MUTATIONS_PER_SEED: usize = 200;
const RANDOM_INPUTS: usize = 500;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(bound.max(1)).unwrap_or(1)).unwrap_or(0)
    }

    fn byte(&mut self) -> u8 {
        u8::try_from(self.next() & 0xff).unwrap_or(0)
    }
}

fn corpus(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../corpus")
        .join(target);
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "corpus {target} is empty");
    paths
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

fn mutate(seed: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut data = seed.to_vec();
    let operations = 1 + rng.below(8);
    for _ in 0..operations {
        match rng.below(5) {
            0 => {
                if !data.is_empty() {
                    let index = rng.below(data.len());
                    data[index] = rng.byte();
                }
            }
            1 => {
                if !data.is_empty() {
                    let index = rng.below(data.len());
                    data.truncate(index);
                }
            }
            2 => {
                let index = rng.below(data.len() + 1);
                data.insert(index, rng.byte());
            }
            3 => {
                if !data.is_empty() {
                    let index = rng.below(data.len());
                    let count = rng.below(data.len() - index + 1);
                    data.drain(index..index + count);
                }
            }
            _ => {
                let index = rng.below(data.len() + 1);
                let byte = rng.byte();
                let count = rng.below(16);
                for _ in 0..count {
                    data.insert(index, byte);
                }
            }
        }
    }
    data.truncate(64 * 1024);
    data
}

fn random_input(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let len = rng.below(max_len + 1);
    (0..len).map(|_| rng.byte()).collect()
}

fn exercise_fig(data: &[u8], limits: &Limits) -> Option<FigArchive> {
    let archive = FigArchive::read_with_limits(data, limits).ok();
    if let Some(archive) = &archive
        && let Ok(document) = archive.document()
    {
        exercise_document(&document);
    }
    if let Ok(document) = Document::open_with_limits(data, limits) {
        exercise_document(&document);
    }
    archive
}

fn exercise_document(document: &Document) {
    let _ = document.page_manifest();
    for page in 0..document.index.pages.len() {
        let Some(expansion) = document.expand_page(page) else {
            continue;
        };
        if let Ok(values) = document.properties(&expansion) {
            for layer in expansion.occurrences.keys() {
                let _ = values.of(layer);
            }
        }
    }
}

fn exercise_acp(data: &[u8]) {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = PermissionOptionKind::parse(text);
        let _ = classify_mode(text);
    }
    let Ok(value) = serde_json::from_slice::<Value>(data) else {
        return;
    };
    let _ = serde_json::from_value::<QuestionRequest>(value.clone());
    let _ = serde_json::from_value::<Question>(value.clone());
    let _ = serde_json::from_value::<QuestionResponse>(value.clone());
    let _ = serde_json::from_value::<ElicitationValue>(value.clone());
    let _ = serde_json::from_value::<ElicitationContent>(value.clone());
    let _ = serde_json::from_value::<McpServerConfig>(value.clone());
    let _ = redact_sensitive(value);
}

fn exercise_jsonrpc(data: &[u8]) {
    let limits = JsonLimits::default();
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = parse_json_bounded(text, &limits);
        let _ = parse_message(text, &limits);
    }
    let mut reader = Cursor::new(data);
    let _ = read_ndjson_line(&mut reader, 64 * 1024);
}

fn build_mcp_server() -> McpServer {
    let mut config = McpConfig::new()
        .with_root(std::env::temp_dir())
        .with_max_message_bytes(64 * 1024)
        .with_max_response_bytes(256 * 1024)
        .with_max_depth(32);
    for name in ToolRegistry::builtin().names() {
        config = config.without_tool(name);
    }
    McpServer::new(config).unwrap()
}

fn exercise_mcp(server: &mut McpServer, data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        let _ = serde_json::from_value::<ToolDefinition>(value.clone());
        let _ = serde_json::from_value::<CallToolResult>(value.clone());
        let _ = serde_json::from_value::<ListToolsResult>(value);
    }
    let _ = parse_message(text, &JsonLimits::default());
    let _ = server.handle_message(text);
}

#[test]
fn fig_corpus_and_mutations_do_not_panic() {
    let seeds = corpus("fig");
    let mut valid_read = false;
    for (_, seed) in &seeds {
        if exercise_fig(seed, &Limits::default()).is_some() {
            valid_read = true;
        }
    }
    assert!(valid_read);
    let mut rng = Rng::new(0x51f1_6a7d);
    let small_limits = Limits {
        max_schema_bytes: 64 * 1024,
        max_message_bytes: 512 * 1024,
        max_canvas_bytes: 1024 * 1024,
        max_thumbnail_bytes: 128 * 1024,
        max_meta_bytes: 64 * 1024,
        max_asset_bytes: 256 * 1024,
        max_total_bytes: 2 * 1024 * 1024,
        max_entries: 256,
    };
    for (_, seed) in &seeds {
        for _ in 0..MUTATIONS_PER_SEED {
            let input = mutate(seed, &mut rng);
            let _ = exercise_fig(&input, &small_limits);
        }
    }
    for _ in 0..RANDOM_INPUTS {
        let input = random_input(&mut rng, 512);
        let _ = exercise_fig(&input, &small_limits);
    }
}

#[test]
fn svg_corpus_and_mutations_do_not_panic() {
    let seeds = corpus("svg");
    assert!(seeds.iter().any(|(path, bytes)| {
        path.extension().is_some_and(|ext| ext == "svg")
            && read_document_with_format(bytes, DocumentFormat::Svg).is_ok()
    }));
    let mut rng = Rng::new(0x5c9_9b1d);
    for (_, seed) in &seeds {
        for _ in 0..MUTATIONS_PER_SEED {
            let input = mutate(seed, &mut rng);
            let _ = read_document_with_format(&input, DocumentFormat::Svg);
        }
    }
    for _ in 0..RANDOM_INPUTS {
        let input = random_input(&mut rng, 512);
        let _ = read_document_with_format(&input, DocumentFormat::Svg);
    }
}

#[test]
fn acp_json_corpus_and_mutations_do_not_panic() {
    let seeds = corpus("acp_json");
    assert!(
        seeds
            .iter()
            .any(|(_, bytes)| serde_json::from_slice::<Value>(bytes).is_ok())
    );
    let mut rng = Rng::new(0xac9_12e3);
    for (_, seed) in &seeds {
        for _ in 0..MUTATIONS_PER_SEED {
            exercise_acp(&mutate(seed, &mut rng));
        }
    }
    for _ in 0..RANDOM_INPUTS {
        exercise_acp(&random_input(&mut rng, 512));
    }
}

#[test]
fn mcp_corpus_and_mutations_do_not_panic() {
    let seeds = corpus("mcp");
    let mut server = build_mcp_server();
    assert!(
        seeds
            .iter()
            .any(|(_, bytes)| std::str::from_utf8(bytes).is_ok())
    );
    let mut rng = Rng::new(0x6d3_48a1);
    for (_, seed) in &seeds {
        for _ in 0..MUTATIONS_PER_SEED {
            let input = mutate(seed, &mut rng);
            exercise_mcp(&mut server, &input);
        }
    }
    for _ in 0..RANDOM_INPUTS {
        let input = random_input(&mut rng, 512);
        exercise_mcp(&mut server, &input);
    }
}

#[test]
fn jsonrpc_corpus_and_mutations_do_not_panic() {
    let seeds = corpus("jsonrpc");
    assert!(
        seeds
            .iter()
            .any(|(_, bytes)| std::str::from_utf8(bytes).is_ok())
    );
    let mut rng = Rng::new(0x1a2b_3c4d);
    for (_, seed) in &seeds {
        for _ in 0..MUTATIONS_PER_SEED {
            exercise_jsonrpc(&mutate(seed, &mut rng));
        }
    }
    for _ in 0..RANDOM_INPUTS {
        exercise_jsonrpc(&random_input(&mut rng, 512));
    }
}

#[test]
fn font_corpus_and_mutations_do_not_panic() {
    let seeds = corpus("font");
    let valid = seeds.iter().any(|(_, bytes)| {
        let mut engine = TextEngine::new_without_system_fonts();
        engine.register_font_bytes(bytes, None).is_ok()
    });
    assert!(valid, "font corpus needs at least one valid font");
    let mut engine = TextEngine::new_without_system_fonts();
    let _ = engine.register_font_bytes(&seeds[0].1, None);
    let mut rng = Rng::new(0xf0f7_51a3);
    for (_, seed) in &seeds {
        for _ in 0..MUTATIONS_PER_SEED / 2 {
            let input = mutate(seed, &mut rng);
            let mut engine = TextEngine::new_without_system_fonts();
            let _ = engine.register_font_bytes(&input, None);
        }
    }
    for _ in 0..RANDOM_INPUTS / 2 {
        let input = random_input(&mut rng, 512);
        let mut engine = TextEngine::new_without_system_fonts();
        let _ = engine.register_font_bytes(&input, None);
    }
}
