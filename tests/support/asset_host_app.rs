//! `config.asset_host`: every asset path is written on the host, as Rails 8.1 writes it, and `ActionController::Base.asset_host=`
//! changes it as the app runs. Shared by `emit_and_run::asset_host` (ruby) and `spinel_toolchain::asset_host` (the Spinel lane).

use super::emit_and_run;

pub const TEST: &str = "test/controllers/hosted_assets_controller_test.rb";

pub fn app() -> emit_and_run::Overlay {
    emit_and_run::real_blog()
        .write("config/initializers/asset_host.rb", "Rails.application.config.action_controller.asset_host = ENV.fetch(\"ASSET_HOST\", \"https://cdn.dev\")\n")
        .write("config/importmap.rb", "enable_integrity!\npin \"application\"\npin \"/entry\", to: \"/entry.js\", preload: false\npin \"own\", to: \"/own.js\", preload: \"admin\", integrity: \"sha384-abc\"\n")
        .write("app/controllers/hosted_assets_controller.rb", "class HostedAssetsController < ApplicationController\n  layout false\n\n  def index\n    @image = \"/b.png\"\n  end\nend\n")
        .write(
            "app/views/hosted_assets/index.html.erb",
            r##"[path]<%= asset_path "/a.png?x=1" %>
[image]<%= image_tag "/a.png" %>
[ivar]<%= image_tag @image, class: "avatar" %>
[url]<%= image_url "/a.png" %>
[far]<%= image_tag "https://o.dev/a.png" %>
[css]<%= stylesheet_link_tag "/site" %>
[js]<%= javascript_include_tag "/site" %>
[map]<%= javascript_importmap_tags "admin" %>
[script]<%= javascript_path "/app" %>
[skip]<%= image_path "logo.png", skip_pipeline: true %>
[end]
"##,
        )
        .edit("config/routes.rb", "Rails.application.routes.draw do\n", "Rails.application.routes.draw do\n  get \"/hosted_assets\", to: \"hosted_assets#index\"\n")
        .write(
            TEST,
            r##"require "test_helper"

class HostedAssetsControllerTest < ActionDispatch::IntegrationTest
  def part(name, following)
    response.body.split("[#{name}]").last.split("[#{following}]").first.strip
  end

  test "the configured host" do
    get "/hosted_assets"
    assert_equal "https://cdn.dev/a.png?x=1", part("path", "image")
    assert_equal %(<img src="https://cdn.dev/a.png" />), part("image", "ivar")
    assert_equal %(<img class="avatar" src="https://cdn.dev/b.png" />), part("ivar", "url")
    assert_equal "https://cdn.dev/a.png", part("url", "far")
    assert_equal %(<img src="https://o.dev/a.png" />), part("far", "css")
    assert_equal %(<link rel="stylesheet" href="https://cdn.dev/site.css" />), part("css", "js")
    assert_equal %(<script src="https://cdn.dev/site.js"></script>), part("js", "map")
    assert_match %r{"application": "https://cdn\.dev/assets/application[^/"]*\.js"}, part("map", "script")
    assert_includes part("map", "script"), %("own": "https://cdn.dev/own.js")
    assert_includes part("map", "script"), %("/entry": "https://cdn.dev/entry.js")
    assert_includes part("map", "script"), %("integrity": {\n    "https://cdn.dev/own.js": "sha384-abc"\n  })
    assert_includes part("map", "script"), %(<link rel="modulepreload" href="https://cdn.dev/own.js" integrity="sha384-abc">)
    assert_equal "https://cdn.dev/app.js", part("script", "skip")
    assert_equal "https://cdn.dev/images/logo.png", part("skip", "end")
    assert_match %r{<link rel="modulepreload" href="https://cdn\.dev/assets/application[^/"]*\.js">}, part("map", "script")
  end

  test "a host given as the app runs" do
    before = ActionController::Base.asset_host
    { "cdn.dev" => "http://cdn.dev", "//cdn.dev/base/" => "//cdn.dev/base", "https://cdn%d.dev" => "https://cdn2.dev" }.each do |host, written|
      ActionController::Base.asset_host = host
      get "/hosted_assets"
      assert_equal %(<img src="#{written}/a.png" />), part("image", "ivar")
    end
    ActionController::Base.asset_host = false
    get "/hosted_assets"
    assert_equal %(<img src="/a.png" />), part("image", "ivar")
    assert_equal "http://www.example.com/a.png", part("url", "far")
  ensure
    ActionController::Base.asset_host = before
  end
end
"##,
        )
}
