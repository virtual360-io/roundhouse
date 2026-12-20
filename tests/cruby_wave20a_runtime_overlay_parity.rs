#[path = "support/emit_and_run.rs"]
mod emit_and_run;

#[test]
fn cruby_wave20a_runtime_and_test_overlay_parity() {
    let app = emit_and_run::empty_app()
        .write(
            "db/schema.rb",
            r#"ActiveRecord::Schema[8.1].define(version: 1) do
  create_table "items", force: :cascade do |t|
    t.string "name", null: false
    t.text "details"
    t.datetime "created_at", null: false
    t.datetime "updated_at", null: false
  end
end
"#,
        )
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write(
            "app/models/item.rb",
            r#"class Item < ApplicationRecord
  serialize :details, coder: JSON
end
"#,
        )
        .write(
            "app/jobs/application_job.rb",
            "class ApplicationJob < ActiveJob::Base\nend\n",
        )
        .write(
            "app/jobs/ping_job.rb",
            r#"class PingJob < ApplicationJob
  def perform(label)
    Item.create!(name: label)
  end
end
"#,
        )
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write(
            "app/controllers/cookies_controller.rb",
            r#"class CookiesController < ApplicationController
  def write
    cookies.permanent[:pref] = { value: "1", same_site: :lax }
    head :ok
  end
end
"#,
        )
        .write(
            "config/routes.rb",
            r#"Rails.application.routes.draw do
  get "/cookies/write", to: "cookies#write"
end
"#,
        )
        .write(
            "test/models/wave20a_test.rb",
            r##"require "test_helper"

class Wave20aTest < ActionDispatch::IntegrationTest
  test "tag_attr, text_area_tag, and highlight" do
    attr_html = ActionView::ViewHelpers.tag_attr("data", { fact: "save-filters", enable_on_load_target: "control" })
    assert_includes attr_html, 'data-fact="save-filters"'
    assert_includes attr_html, 'data-enable-on-load-target="control"'
    assert_equal ' disabled="disabled"', ActionView::ViewHelpers.tag_attr("disabled", true)
    assert_equal "", ActionView::ViewHelpers.tag_attr("disabled", false)

    ta = ActionView::ViewHelpers.text_area_tag("note", "hi", id: "custom_note")
    assert_equal 1, ta.scan(/\bid=/).length
    assert_includes ta, 'id="custom_note"'

    hl = ActionView::ViewHelpers.highlight("Hello Rails world", ["rails"], sanitize: false)
    assert_equal "Hello <mark>Rails</mark> world", hl.to_s
    assert_predicate hl, :html_safe?
  end

  test "exec_query arity, _written_sql JSON Hash, ActiveSupport.sole on Result, and exclude?" do
    Item.insert_all([{ name: "alpha", details: { "step" => 1 }, created_at: Time.now.utc, updated_at: Time.now.utc }])
    item = Item.find_by(name: "alpha")
    assert_equal({ "step" => 1 }, item.details)

    res = ActiveRecord::Base.connection.exec_query("SELECT name FROM items WHERE name = ?", "SQL", ["alpha"])
    row = ActiveSupport.sole(res)
    assert_equal "alpha", row["name"]
    assert_equal true, %w[a b].exclude?("c")
    assert_equal false, %w[a b].exclude?("a")
  end

  test "nested perform_enqueued_jobs preserves ENQUEUE_ONLY depth" do
    perform_enqueued_jobs do
      perform_enqueued_jobs do
        PingJob.perform_later("inner")
      end
    end
    assert_equal 1, Item.where(name: "inner").count

    perform_enqueued_jobs do
      PingJob.perform_later("after-nested")
    end
    assert_equal 1, Item.where(name: "after-nested").count
  end

  test "Turbo.with_request_id, capture_turbo_stream_broadcasts attributes, and broadcast.action_cable notification" do
    events = []
    sub = ActiveSupport::Notifications.subscribe("broadcast.action_cable") do |_name, _s, _f, _id, payload|
      events << payload
    end
    begin
      streams = capture_turbo_stream_broadcasts("demo") do
        Turbo.with_request_id("req-42") do
          Turbo::StreamsChannel.broadcast_refresh_to("demo")
        end
        Broadcasts.record(action: :replace, stream: "demo", target: "", html: "<p>ok</p>", attributes: ' targets="#panel"')
      end
      assert_equal 2, streams.length
      assert_equal "refresh", streams[0]["action"]
      assert_equal "req-42", streams[0]["request-id"]
      assert_equal "#panel", streams[1]["targets"]
      assert_equal 2, events.length
      assert_equal "demo", events.first[:broadcasting]
    ensure
      ActiveSupport::Notifications.unsubscribe(sub)
    end
  end

  test "ActionText Content#to_plain_text inter-block newlines and ContentHelper setters" do
    content = ActionText::Content.new("<p>Veja a <a href=\"https://example.com\">spec</a></p>\n<ul>\n<li>um</li>\n<li>dois</li>\n</ul>\n")
    assert_equal "Veja a spec\n\n• um\n• dois", content.to_plain_text

    prev_tags = ActionText::ContentHelper.allowed_tags
    begin
      ActionText::ContentHelper.allowed_tags = prev_tags + ["table", "tr", "td"]
      assert_includes ActionText::ContentHelper.allowed_tags, "table"
    ensure
      ActionText::ContentHelper.allowed_tags = nil
    end
  end

  test "cookies.permanent options Hash and ApplicationController.render inline" do
    get "/cookies/write"
    assert_response :ok
    assert_equal "1", cookies["pref"]

    rendered = ApplicationController.render(inline: "<span><%= label %></span>", locals: { label: "ok" })
    assert_equal "<span>ok</span>", rendered
  end
end
"##,
        );

    app.run_test("test/models/wave20a_test.rb").assert_passes();
}
