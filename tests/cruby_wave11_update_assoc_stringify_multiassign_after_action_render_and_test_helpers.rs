//! Wave 11 CRuby parity regression suite:
//! - `belongs_to` association keys in dynamic `update!` hashes (`**{ vm: vm }.merge(...)`)
//! - Preserving `.stringify_keys` on CRuby when `.to_h` carries symbol keys at runtime
//! - Coercing top-level rest multi-write RHS (`field, = nil`, `a, *b = nil`) via `Array.try_convert`
//! - Numbered block parameters (`_1`, `_2`) inside yield partials (`yield_partials`)
//! - Preserving non-literal keyword defaults in `test/test_helper.rb` helpers
//! - Running `after_action` inside `around_action` (Rails `ActiveSupport::Callbacks` order)
//! - Bare `__FILE__` when comparing runtime callsite `.path != __FILE__`
//! - Deduplicating repeated join hops in multi-hop `joins` chains
//! - CRuby dynamic view `render`, `ActionView::TestCase#render`/`flash`/`tag`, `turbo_stream`, and `Relation#explain`
//! - Carrying `docs/` and executable `images/` helper scripts without false secret skipping
#[path = "support/emit_and_run.rs"]
mod emit_and_run;

#[test]
fn cruby_wave11_compiler_and_runtime_parity() {
    let run = emit_and_run::empty_app()
        .write(
            "db/schema.rb",
            r#"ActiveRecord::Schema.define(version: 1) do
  create_table :vms do |t|
    t.string :name
  end
  create_table :containers do |t|
    t.integer :vm_id
    t.string :state
  end
  create_table :boards do |t|
    t.string :name
  end
  create_table :cards do |t|
    t.integer :board_id
    t.string :title
  end
  create_table :comments do |t|
    t.integer :card_id
    t.string :body
  end
end
"#,
        )
        .write(
            "config/routes.rb",
            r#"Rails.application.routes.draw do
  get "/boards/:id", to: "boards#show"
  post "/boards/:id/refuse", to: "boards#refuse"
end
"#,
        )
        .write("docs/api.md", "# API Docs\n")
        .write("images/publish_credential", "#!/bin/sh\necho ok\n")
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n",
        )
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write(
            "app/models/vm.rb",
            "class Vm < ApplicationRecord\n  has_many :containers\nend\n",
        )
        .write(
            "app/models/container.rb",
            r#"class Container < ApplicationRecord
  belongs_to :vm, optional: true

  def deploy_to!(target_vm, extra = {})
    update!(**{ vm: target_vm, state: "running" }.merge(extra))
  end

  def normalize_rows(rows)
    Array(rows).map { |r| r.to_h.stringify_keys }
  end

  def first_change(entries)
    field, = entries.find { |k, _v| k == "state" }
    field
  end
end
"#,
        )
        .write(
            "app/models/board.rb",
            "class Board < ApplicationRecord\n  has_many :cards\nend\n",
        )
        .write(
            "app/models/card.rb",
            "class Card < ApplicationRecord\n  belongs_to :board\n  has_many :comments\nend\n",
        )
        .write(
            "app/models/comment.rb",
            r#"class Comment < ApplicationRecord
  belongs_to :card

  def self.for_board(board_id)
    joins(:card).joins(card: :board).where(boards: { id: board_id })
  end
end
"#,
        )
        .write(
            "app/services/callsite_probe.rb",
            r#"class CallsiteProbe
  def self.outer_path
    find_caller
  end

  def self.find_caller
    loc = caller_locations.find { |it| it.path.include?("test/") || (it.path.include?("app/") && it.path != __FILE__) }
    loc&.path
  end
end
"#,
        )
        .write(
            "app/views/shared/_toast.html.erb",
            r#"<%# locals: (kind: "notice", tag_name: :p) -%>
<<%= tag_name %> class="toast-<%= kind %>"><%= yield %></<%= tag_name %>>
"#,
        )
        .write(
            "app/views/shared/_panel.html.erb",
            r#"<%# locals: (kind: "notice", tag_name: :p, yield_body: nil) -%>
<<%= tag_name %> class="toast-<%= kind %>"><%= yield_body %></<%= tag_name %>>
"#,
        )
        .write(
            "app/views/boards/_spot.html.erb",
            r#"<%# locals: (board:, label:) -%>
<div class="spot"><%= board.name %>:<%= label %></div>
"#,
        )
        .write(
            "app/views/boards/show.html.erb",
            r##"<div id="board">
<%= render layout: "shared/toast", locals: { kind: "info" } do %><%= [ ["a", 1], ["b", 2] ].map { "#{_1}=#{_2}" }.join(",") %><% end %>
<%= render("boards/spot", **{ board: @board }.merge(@spot_opts)) %>
</div>
"##,
        )
        .write(
            "app/controllers/boards_controller.rb",
            r#"class BoardsController < ApplicationController
  around_action :wrap_measure, only: :show
  after_action :record_after, only: :show

  def show
    @board = Board.find(params[:id])
    @spot_opts = { label: "ok" }
  end

  def refuse
    b = Board.find(params[:id])
    streams = [
      turbo_stream.replace("notice_box", partial: "boards/spot", locals: { board: b, label: "refused" }),
      turbo_stream.replace_all(".err", html: "<span>bad</span>")
    ]
    return send(:render, turbo_stream: streams, status: :unprocessable_entity)
  end

  private

  def wrap_measure
    @inside_around = true
    yield
  ensure
    @inside_around = false
  end

  def record_after
    response.set_header("X-Inside-Around", @inside_around ? "yes" : "no")
  end
end
"#,
        )
        .write(
            "test/test_helper.rb",
            r#"class ActiveSupport::TestCase
  def build_timed_opts(expires: 2.hours.from_now, token: nil)
    { expires: expires, token: token }
  end
end
"#,
        )
        .write(
            "test/controllers/wave11_test.rb",
            r#"require "test_helper"

class Wave11Test < ActionDispatch::IntegrationTest
  test "update! sets belongs_to via dynamic hash splat and clears with nil" do
    vm = Vm.create!(name: "vm-1")
    c = Container.create!(state: "pending")
    c.deploy_to!(vm)
    assert_equal [vm.id, "running"], [c.reload.vm_id, c.state]
    c.deploy_to!(nil, state: "stopped")
    assert_nil c.reload.vm_id
    assert_equal "stopped", c.state
  end

  test "stringify_keys works on symbol-keyed hashes returned by to_h" do
    c = Container.new
    rows = c.normalize_rows([{ name: "ci", column_id: 7 }])
    assert_equal [{ "name" => "ci", "column_id" => 7 }], rows
  end

  test "top-level rest multi-write coerces nil and scalars safely" do
    c = Container.new
    assert_nil c.first_change({ "other" => [1, 2] })
    assert_equal "state", c.first_change({ "state" => ["a", "b"] })
    x, *rest = nil
    assert_nil x
    assert_equal [], rest
  end

  test "test_helper keyword helper with non-literal default keeps keywords" do
    opts = build_timed_opts(token: "abc")
    assert_equal "abc", opts[:token]
    assert opts[:expires].respond_to?(:iso8601)
  end

  test "after_action runs inside around_action and view renders numbered block params + dynamic render" do
    b = Board.create!(name: "Dev")
    get "/boards/#{b.id}"
    assert_response :ok
    assert_equal "yes", response.headers["X-Inside-Around"]
    assert_includes response.body, "a=1,b=2"
    assert_includes response.body, "Dev:ok"
  end

  test "turbo_stream builder and render turbo_stream array" do
    b = Board.create!(name: "Dev")
    post "/boards/#{b.id}/refuse"
    assert_response :unprocessable_entity
    assert_includes response.content_type, "text/vnd.turbo-stream.html"
    assert_includes response.body, '<turbo-stream action="replace" target="notice_box"><template>'
    assert_includes response.body, "Dev:refused"
    assert_includes response.body, '<turbo-stream action="replace" targets=".err"><template><span>bad</span></template></turbo-stream>'
  end

  test "caller_locations excludes relocated file via bare __FILE__" do
    path = CallsiteProbe.outer_path
    refute_nil path
    refute path.end_with?("callsite_probe.rb"), "expected caller outside callsite_probe.rb, got #{path}"
  end

  test "multi-hop joins deduplicate repeated join clauses and explain returns plan" do
    b = Board.create!(name: "Dev")
    card = Card.create!(board: b, title: "T1")
    Comment.create!(card: card, body: "hi")
    rel = Comment.for_board(b.id)
    assert_equal 1, rel.count
    plan = rel.explain
    assert_includes plan, "EXPLAIN for:"
  end

  test "docs and images helper scripts are carried in emitted tree" do
    assert File.file?(Rails.root.join("docs/api.md"))
    assert File.file?(Rails.root.join("images/publish_credential"))
  end
end
"#,
        )
        .write(
            "test/helpers/wave11_view_test.rb",
            r#"require "test_helper"

class Wave11ViewTest < ActionView::TestCase
  test "ActionView::TestCase supports render layout/inline, tag builder, and flash" do
    flash[:notice] = "Saved"
    assert_equal "Saved", flash[:notice]
    out = render(layout: "shared/panel", locals: { kind: "notice", tag_name: :section }) { tag.h2("Done", id: "hdr") }
    assert_equal '<section class="toast-notice"><h2 id="hdr">Done</h2></section>', out.strip
    assert_select "section.toast-notice"
    assert_select "h2#hdr", text: "Done"

    inline_out = render inline: "<%= render layout: \"shared/panel\", locals: { kind: \"alert\" } do %>Watch out<% end %>"
    assert_includes inline_out, '<p class="toast-alert">Watch out</p>'
    assert_select "p.toast-alert", text: "Watch out"
  end
end
"#,
        )
        .run_tests(&[
            "test/models/wave11_test.rb",
            "test/helpers/wave11_view_test.rb",
        ]);

    run.assert_passes();
}
