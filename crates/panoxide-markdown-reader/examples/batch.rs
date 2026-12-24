use panoxide_core::*;
fn main() {
    let s = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let mut out = String::new();
    for rec in s.split('\x1e') {
        let Some((fmt, text)) = rec.split_once('\x1f') else { continue };
        let spec = match ext::parse_format_spec(fmt, true) {
            Ok(s) => s,
            Err(e) => {
                out.push_str(&format!("ERR {e}\n"));
                continue;
            }
        };
        let opts = ReaderOptions {
            format: spec.name.clone(),
            extensions: spec.extensions,
            preserve_tabs: true,
            ..Default::default()
        };
        let mut env = Env::default();
        match panoxide_markdown_reader::read_markdown(&Input::Text(text.replace('\r', "")), &opts, &mut env) {
            Ok(d) => out.push_str(&d.to_json()),
            Err(e) => out.push_str(&format!("ERR {}", e.to_string().replace('\n', "\\n"))),
        }
        out.push('\n');
    }
    print!("{out}");
}
