//! An `Importmap::Map` the app builds itself, beside what importmap-rails 2.2.3 answers on Rails 8.1. Shared by
//! `emit_and_run::importmap_map` (ruby) and `spinel_toolchain::importmap_map` (the Spinel lane).

use super::emit_and_run;

pub const TEST: &str = "test/models/script_map_test.rb";

pub fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog()
        .write("app/javascript/widgets/index.js", "export {}\n")
        .write("app/javascript/widgets/special_index.js", "export {}\n")
        .write("app/javascript/widgets/menu/index.js", "export {}\n")
        .write(
            "app/models/script_map.rb",
            r##"class ScriptMap
  def self.build
    Importmap::Map.new.draw do
      pin "application", preload: false
      pin "far", to: "https://x.dev/far.js"
      pin "nowhere"
      pin "turbo", to: "turbo.min.js", preload: false
      pin_all_from Rails.root.join("app/javascript/widgets/"), under: "widgets", preload: "admin"
    end
  end
end
"##,
        )
        .write(
            TEST,
            r##"require "test_helper"

class ScriptMapTest < ActiveSupport::TestCase
  setup do
    @map = ScriptMap.build
  end

  def helpers
    ApplicationController.helpers
  end

  test "the JSON holds what an asset serves" do
    imports = JSON.parse(@map.to_json(resolver: helpers))["imports"]
    assert_equal ["application", "far", "turbo", "widgets", "widgets/menu", "widgets/special_index"], imports.keys.sort
    assert_equal "https://x.dev/far.js", imports["far"]
    assert_match %r{\A/assets/widgets/menu/index[^/]*\.js\z}, imports["widgets/menu"]
    assert_match(/\A\w{40}\z/, @map.digest(resolver: helpers))
  end

  test "an entry point preloads its own" do
    assert_equal ["https://x.dev/far.js"], @map.preloaded_module_paths(resolver: helpers)
    assert_equal 4, @map.preloaded_module_paths(resolver: helpers, entry_point: "admin", cache_key: "admin").size
    packages = @map.preloaded_module_packages(resolver: helpers)
    assert_equal "far", packages["https://x.dev/far.js"].name
  end

  test "a later pin empties what is cached" do
    before = @map.to_json(resolver: helpers)
    assert_equal before, @map.to_json(resolver: helpers)
    @map.pin "late", to: "https://x.dev/late.js"
    assert_not_equal before, @map.to_json(resolver: helpers)
    assert_equal ["https://x.dev/far.js", "https://x.dev/late.js"], @map.preloaded_module_paths(resolver: helpers)
  end

  test "integrity is written where it is enabled" do
    map = Importmap::Map.new
    map.pin "own", to: "https://x.dev/own.js", integrity: "sha384-abc"
    assert_nil JSON.parse(map.to_json(resolver: helpers))["integrity"]
    map.enable_integrity!
    assert_equal({ "https://x.dev/own.js" => "sha384-abc" }, JSON.parse(map.to_json(resolver: helpers))["integrity"])
  end
end
"##,
        )
}
