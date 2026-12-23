fn main() {
    let html = r#"<!doctype html><html><head><style>
    .card { position: absolute; left: 10px; top: 20px; width: 200px; height: 100px; background-color: #ff0000; border-radius: 8px; box-shadow: 0 2px 4px rgba(0,0,0,0.5); }
    .row { display: flex; flex-direction: row; gap: 12px; padding: 8px; align-items: center; }
    .item { width: 50px; height: 30px; background: linear-gradient(to right, #ff0000, #0000ff); color: white; font-size: 14px; font-family: Inter, sans-serif; }
    </style></head><body><div class="card"><div class="row"><div class="item">Hello</div><img src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" style="width:20px;height:20px"><span>World</span></div></div></body></html>"#;
    open_pencil_html_engine::open(html, None, 800, 600);
    for _ in 0..10 {
        let reqs = open_pencil_html_engine::pump();
        if reqs.is_empty() {
            break;
        }
        for (id, url) in reqs {
            eprintln!("REQ {id} {url}");
            open_pencil_html_engine::fail(id);
        }
    }
    let cap = open_pencil_html_engine::capture(false);
    let mut stdout = std::io::stdout().lock();
    let _ = std::io::Write::write_all(&mut stdout, format!("{cap}\n").as_bytes());
}
