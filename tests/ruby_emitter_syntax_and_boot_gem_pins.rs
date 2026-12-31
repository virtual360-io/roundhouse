//! End-to-end regressions for Ruby 4.0 syntax edge cases and `boot.rb` locked gem pins:
//! 1. `I18n.t(key, scope: ..., **)` lowered to `I18n.translate_any` with trailing
//!    positional args wraps the forwarded keyword pair packet in `{ ..., ** }`.
//! 2. Word-form `and` / `or` inside Hash values (`{ a: x and y }`) is parenthesized.
//! 3. Zero-arg `do ... end` block sends inside keyword args (`f a: [1].reject do ... end, b: 2`)
//!    are parenthesized so `do ... end` does not attach to the outer call.
//! 4. `I18n.with_locale(loc) { next val if cond; fallback }` preserves block jump semantics
//!    without emitting an invalid bare `next` inside `begin ... ensure`.
//! 5. Keyword-only `form_with id: ..., local: true, data: { ... } do` emits a braced Hash
//!    on the hoisted `opts` assignment (`opts = { id: ..., ... }`).
//! 6. Empty `turbo_frame_tag :id do %><% end %>` emits no empty `.to_s` escape call.
//! 7. Uppercase view ivar (`@Ticket`) renames its formal parameter (`_Ticket`) instead of
//!    emitting an invalid constant formal argument.
//! 8. `boot.rb` activates locked gem versions (e.g. `rack`) from `Gemfile.lock` before
//!    eagerly requiring runtime gems.

#[path = "support/emit_and_run.rs"]
mod emit_and_run;

use std::process::Command;

use roundhouse::project::BuildTarget;

#[test]
fn ruby_emitter_syntax_edge_cases_parse_and_run_cleanly() {
    let helper = r#"class SyntaxEdgeHelper
  SCOPE = %i[edge].freeze

  def self.translate_fwd(key, **)
    I18n.t(key, scope: SCOPE, **)
  end

  def self.hash_with_word_and(flag)
    { a: (flag and (flag ? "yes" : "no")), b: 1 }
  end

  def self.take_kwargs(first, collection:, include_blank:)
    [first, collection, include_blank]
  end

  def self.do_block_in_kwarg(vals)
    take_kwargs :x, collection: vals.reject(&:nil?), include_blank: true
  end

  def self.locale_with_next(early)
    I18n.with_locale(:fr) do
      next "early:#{I18n.locale}" if early
      "late:#{I18n.locale}"
    end
  end
end
"#;

    let run = emit_and_run::real_blog()
        .write("config/locales/en.yml", "en:\n  edge:\n    hello: \"Hi %{who}\"\n")
        .write("config/locales/fr.yml", "fr:\n  edge:\n    hello: \"Bonjour %{who}\"\n")
        .write("app/lib/syntax_edge_helper.rb", helper)
        .write(
            "app/controllers/edge_views_controller.rb",
            "class EdgeViewsController < ApplicationController\n  def show\n    @Ticket = \"T-42\"\n  end\nend\n",
        )
        .write(
            "app/views/edge_views/show.html.erb",
            r#"<p><%= @Ticket %></p>
<%= turbo_frame_tag :empty_frame do %><% end %>
<%= form_with id: "edge-form", local: true, data: { action: "submit->edge#save" } do %>
  <span>inside</span>
<% end %>
"#,
        )
        .edit(
            "config/routes.rb",
            "Rails.application.routes.draw do\n",
            "Rails.application.routes.draw do\n  get \"/edge_view\", to: \"edge_views#show\"\n",
        )
        .run_ruby(
            r#"
raise "translate_fwd failed" unless SyntaxEdgeHelper.translate_fwd(:hello, who: "Ada") == "Hi Ada"
h = SyntaxEdgeHelper.hash_with_word_and(true)
raise "hash_with_word_and failed: #{h.inspect}" unless h == { a: "yes", b: 1 }
kw = SyntaxEdgeHelper.do_block_in_kwarg([1, nil, 2])
raise "do_block_in_kwarg failed: #{kw.inspect}" unless kw == [:x, [1, 2], true]
raise "locale_with_next(true) failed" unless SyntaxEdgeHelper.locale_with_next(true) == "early:fr"
raise "locale not restored after early next: #{I18n.locale}" unless I18n.locale.to_sym == :en
raise "locale_with_next(false) failed" unless SyntaxEdgeHelper.locale_with_next(false) == "late:fr"
raise "locale not restored after normal return: #{I18n.locale}" unless I18n.locale.to_sym == :en
html = Views::EdgeViews.show("T-42")
raise "view render missing Ticket: #{html}" unless html.include?("<p>T-42</p>")
raise "view render missing empty turbo-frame: #{html}" unless html.include?("<turbo-frame id=\"empty_frame\"></turbo-frame>")
raise "view render missing form: #{html}" unless html.include?("id=\"edge-form\"")
puts "syntax_edges_ok"
"#,
        );

    for rel in [
        "app/models/syntax_edge_helper.rb",
        "app/views/edge_views/show.rb",
    ] {
        let path = run.emitted.join(rel);
        let out = Command::new("ruby")
            .args(["-c", path.to_str().unwrap()])
            .output()
            .expect("ruby -c");
        assert!(
            out.status.success(),
            "ruby -c failed for {rel}:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    run.assert_passes();
    assert!(run.stdout.contains("syntax_edges_ok"), "{}", run.stdout);
}

#[test]
fn boot_rb_activates_locked_rack_version_before_eager_requires() {
    let fixture = roundhouse::fixtures::real_blog();
    let raw_lock = std::fs::read_to_string(fixture.join("Gemfile.lock")).unwrap();
    let mut replaced_addr = false;
    let mut lock_lines: Vec<String> = raw_lock
        .lines()
        .map(|line| {
            if !replaced_addr && line.starts_with("    addressable (") {
                replaced_addr = true;
                "    addressable (2.9.0-x86_64-linux-gnu)".to_string()
            } else {
                line.to_string()
            }
        })
        .collect();
    if !replaced_addr
        && let Some(pos) = lock_lines.iter().position(|l| l.starts_with("    rack ("))
    {
        lock_lines.insert(pos, "    addressable (2.9.0-x86_64-linux-gnu)".to_string());
    }
    let lock = format!(
        "{}\n",
        lock_lines
            .join("\n")
            .replacen("DEPENDENCIES\n", "DEPENDENCIES\n  addressable\n", 1)
    );
    let gemfile = std::fs::read_to_string(fixture.join("Gemfile")).unwrap() + "gem \"addressable\"\n";

    let (emitted, _errors) = emit_and_run::real_blog()
        .write("Gemfile", &gemfile)
        .write("Gemfile.lock", &lock)
        .write(
            "app/lib/uri_helper.rb",
            "class UriHelper\n  def self.parse(u)\n    Addressable::URI.parse(u).to_s\n  end\nend\n",
        )
        .emit(BuildTarget::Ruby);

    let boot = std::fs::read_to_string(emitted.join("boot.rb")).expect("boot.rb");
    let helper_pos = boot
        .find("_rh_activate_gem = lambda do")
        .expect("expected _rh_activate_gem helper in boot.rb");
    let rack_pin_pos = boot
        .find("_rh_activate_gem.call(\"rack\", ")
        .expect("expected locked rack activation in boot.rb");
    let addr_pin_pos = boot
        .find("_rh_activate_gem.call(\"addressable\", \"2.9.0\", \"2\")")
        .expect("expected platform-stripped addressable pin in boot.rb");
    assert!(
        boot.contains("Gem::RequestSet.new")
            && boot.contains("Gem::UnsatisfiableDependencyError")
            && boot.contains("Gem::Requirement::BadRequirementError"),
        "expected RequestSet atomic dependency check in boot.rb:\n{boot}"
    );
    let req_pos = boot.find("require \"addressable\"").expect("expected require \"addressable\" in boot.rb");
    assert!(
        helper_pos < rack_pin_pos && rack_pin_pos < req_pos && addr_pin_pos < req_pos,
        "expected locked gem activations before eager require:\n{boot}"
    );

    // Verify a failed pin whose transitive dependency is missing does not leave
    // sibling dependencies activated in `Gem.loaded_specs` before fallback `require`.
    let helper_start = boot.find("require \"rubygems/resolver\"").unwrap();
    let helper_end = boot[helper_start..].find("\nend\n").unwrap() + helper_start + 5;
    let helper_src = &boot[helper_start..helper_end];
    let probe = format!(
        r##"
require "tmpdir"
require "fileutils"
Dir.mktmpdir do |dir|
  specs_dir = File.join(dir, "specifications")
  gems_dir = File.join(dir, "gems")
  FileUtils.mkdir_p([specs_dir, gems_dir])
  make_gem = lambda do |name, ver, deps = []|
    lib = File.join(gems_dir, "#{{name}}-#{{ver}}", "lib")
    FileUtils.mkdir_p(lib)
    File.write(File.join(lib, "#{{name}}.rb"), "$loaded_#{{name}} = #{{ver.inspect}}\n")
    dep_lines = deps.map {{ |dn, dr| "  s.add_runtime_dependency #{{dn.inspect}}, #{{dr.inspect}}" }}.join("\n")
    File.write(File.join(specs_dir, "#{{name}}-#{{ver}}.gemspec"), <<~RUBY)
      Gem::Specification.new do |s|
        s.name = #{{name.inspect}}
        s.version = #{{ver.inspect}}
        s.summary = "test"
        s.authors = ["test"]
        s.files = ["lib/#{{name}}.rb"]
      #{{dep_lines}}
      end
    RUBY
  end
  make_gem.call("shareddep", "1.0.0")
  make_gem.call("shareddep", "2.0.0")
  make_gem.call("alpha", "1.0.0", [["shareddep", "= 1.0.0"], ["missingdep", "= 1.0.0"]])
  make_gem.call("alpha", "2.0.0", [["shareddep", "= 2.0.0"]])
  Gem.use_paths(dir, [dir])
{helper_src}
  _rh_activate_gem.call("alpha", "1.0.0", "1")
  raise "leaked shareddep!" if Gem.loaded_specs.key?("shareddep")
  require "alpha"
  raise "expected alpha 2.0.0, got #{{$loaded_alpha.inspect}}" unless $loaded_alpha == "2.0.0"
  puts "atomic_pin_ok"
end
"##
    );
    let out = Command::new("ruby")
        .args(["-e", &probe])
        .output()
        .expect("ruby atomic pin probe");
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("atomic_pin_ok"),
        "atomic pin probe failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
