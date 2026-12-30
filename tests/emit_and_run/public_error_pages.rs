//! `public_error_pages_app` on CRuby.

use super::public_error_pages_app::{ANSWERS, FORGED, app};

#[test]
fn an_error_is_answered_with_the_apps_own_page() {
    let asked: String = ANSWERS.iter().map(|(path, accept, ..)| format!("[\"GET\", {path:?}, {accept:?}], ")).collect();
    let forged: String = FORGED.iter().map(|(accept, ..)| format!("[\"POST\", \"/forged\", {accept:?}], ")).collect();
    let run = app().run_ruby(&format!(
        r##"
require "stringio"
[{asked}{forged}].each do |verb, path, accept|
  env = {{ "REQUEST_METHOD" => verb, "PATH_INFO" => path.split("?")[0], "QUERY_STRING" => path.split("?")[1].to_s, "HTTP_HOST" => "x", "REMOTE_ADDR" => "1.1.1.1", "rack.input" => StringIO.new("") }}
  env["HTTP_ACCEPT"] = accept unless accept.empty?
  status, headers, body = Main.run_rack(env)
  text = +""
  body.each {{ |part| text << part }}
  puts [path, accept, status.to_i, headers.to_h.transform_keys(&:downcase)["content-type"], text].inspect
end
"##
    ));
    run.assert_passes();
    for (path, accept, status, kind, body) in ANSWERS {
        let line = format!("[{path:?}, {accept:?}, {status}, {kind:?}, {body:?}]");
        assert!(run.stdout.contains(&line), "{line}\n{}", run.stdout);
    }
    for (accept, kind, body) in FORGED {
        // The controller answers this one itself, and spells its charset `utf-8`.
        let line = format!("[\"/forged\", {accept:?}, 422, {:?}, {body:?}]", kind.to_lowercase());
        assert!(run.stdout.contains(&line), "{line}\n{}", run.stdout);
    }
}

#[test]
fn config_ru_serves_public_icons_when_static_copies_are_absent() {
    let run = super::emit_and_run::real_blog()
        .write("public/icon.svg", "<svg>pub-svg</svg>")
        .write("public/icon.png", "pub-png-bytes")
        .run_ruby(
            r#"
require "rack"
app, = Rack::Builder.parse_file("config.ru")
get = ->(path) {
  status, headers, body = app.call(Rack::MockRequest.env_for("http://localhost#{path}"))
  buf = +""
  body.each { |chunk| buf << chunk }
  body.close if body.respond_to?(:close)
  [status, headers, buf]
}
st_svg, h_svg, b_svg = get.("/icon.svg")
raise "icon.svg: #{st_svg} #{h_svg.inspect} #{b_svg.inspect}" unless st_svg == 200 && b_svg == "<svg>pub-svg</svg>"
st_png, h_png, b_png = get.("/icon.png")
raise "icon.png: #{st_png} #{h_png.inspect} #{b_png.inspect}" unless st_png == 200 && b_png == "pub-png-bytes"
puts "public icons served cleanly"
"#,
        );
    run.assert_passes();
    assert!(run.stdout.contains("public icons served cleanly"), "{}", run.stdout);
}
