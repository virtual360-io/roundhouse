//! `Kaminari.paginate_array`: a page of a loaded Array, read by a controller, a view and `render json:`. The test passes on
//! Rails 8.1.4 with kaminari 1.2.2.

use super::emit_and_run::{Overlay, empty_app};

pub const TEST: &str = "test/controllers/shelves_controller_test.rb";
const LOCK: &str = "GEM\n  remote: https://rubygems.org/\n  specs:\n    kaminari (1.2.2)\n      kaminari-core (= 1.2.2)\n    kaminari-core (1.2.2)\n\nPLATFORMS\n  ruby\n\nDEPENDENCIES\n  kaminari\n";

pub fn app() -> Overlay {
    empty_app()
        .write("Gemfile.lock", LOCK)
        .write("config/routes.rb", ROUTES)
        .write("db/schema.rb", SCHEMA)
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n",
        )
        .write("app/models/shelf.rb", SHELF)
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write("app/controllers/shelves_controller.rb", CONTROLLER)
        .write("app/views/shelves/index.html.erb", INDEX)
        .write("app/views/shelves/_pages.html.erb", PAGES)
        .write(TEST, ANSWERS)
}

const ROUTES: &str = r##"Rails.application.routes.draw do
  get "/shelves", to: "shelves#index"
  get "/shelves/list", to: "shelves#list"
end
"##;

const SCHEMA: &str = r##"ActiveRecord::Schema.define(version: 1) do
  create_table "shelves" do |t|
    t.string "name"
  end
end
"##;

const SHELF: &str = r##"class Shelf < ApplicationRecord
  def self.labels(page, per)
    rows = order(:name).map { |shelf| { name: shelf.name, long: shelf.name.length > 4 } }
    Kaminari.paginate_array(rows).page(page).per(per)
  end

  def self.numbers(count, **window)
    Kaminari.paginate_array((1..count).to_a, **window)
  end
end
"##;

const CONTROLLER: &str = r##"class ShelvesController < ApplicationController
  def index
    @labels = Shelf.labels(params[:page], params[:per])
  end

  def list
    data = Shelf.labels(params[:page], params[:per])
    response.set_header("X-Total-Count", data.total_count.to_s)
    render json: data
  end
end
"##;

const INDEX: &str = r##"<% if @labels.empty? %>
<p>none</p>
<% end %>
<% @labels.each do |label| %>
<b><%= label[:name] %></b>
<% end %>
<%= render partial: "pages", locals: { pager: @labels } %>
"##;

const PAGES: &str = r##"<i><%= pager.current_page %> of <%= pager.total_pages %>, <%= pager.limit_value %> of <%= pager.total_count %><%= " last" if pager.last_page? %></i>
"##;

const ANSWERS: &str = r##"require "test_helper"

class ShelvesControllerTest < ActionDispatch::IntegrationTest
  setup do
    %w[Atlas Birds Clay Drama Ember].each { |name| Shelf.create!(name: name) }
  end

  test "a view reads the page" do
    get "/shelves", params: { page: "2", per: "2" }
    assert_equal %w[Clay Drama], response.body.scan(/<b>(\w+)<\/b>/).flatten
    assert_includes response.body, "<i>2 of 3, 2 of 5</i>"
    get "/shelves", params: { page: "3", per: "2" }
    assert_equal %w[Ember], response.body.scan(/<b>(\w+)<\/b>/).flatten
    assert_includes response.body, "<i>3 of 3, 2 of 5 last</i>"
    get "/shelves", params: { page: "9", per: "2" }
    assert_includes response.body, "<p>none</p>"
  end

  test "json is the page alone" do
    get "/shelves/list", params: { page: "2", per: "2" }
    assert_equal "5", response.headers["X-Total-Count"]
    assert_equal '[{"name":"Clay","long":false},{"name":"Drama","long":true}]', response.body
  end

  test "the page and its neighbours" do
    middle = Shelf.numbers(7).page(2).per(3)
    assert_equal [4, 5, 6], middle.to_a
    assert_equal [3, 1, 3], [middle.next_page, middle.prev_page, middle.offset_value]
    assert_equal [8, 10, 12], middle.map { |number| number * 2 }
    assert_equal [5], middle.select { |number| number.odd? }
    past = Shelf.numbers(7).page(9).per(3)
    assert_equal [[], nil, nil, true], [past.to_a, past.next_page, past.prev_page, past.out_of_range?]
    whole = Shelf.numbers(30).page(nil).per(nil)
    assert_equal [25, 2, true, false], [whole.size, whole.total_pages, whole.first_page?, whole.last_page?]
  end

  test "a page that starts further on" do
    page = Shelf.numbers(30).page(2).per(5).padding("3")
    assert_equal [[9, 10, 11, 12, 13], 2, 6, 3], [page.to_a, page.current_page, page.total_pages, page.next_page]
    assert_equal [12, 13], Shelf.numbers(13, limit: 5, offset: 11, padding: 1).to_a
    asked = Shelf.numbers(100).page(2)
    asked.padding(25)
    assert_equal [1, 3], [asked.current_page, asked.total_pages]
    raised = assert_raises(ArgumentError) { Shelf.numbers(3).page(1).padding(-1) }
    assert_equal "padding must not be negative", raised.message
  end

  test "a total of its own, and a window" do
    assert_equal [[1, 2, 3], 17], Shelf.numbers(3, total_count: 50).page(2).per(3).then { |page| [page.to_a, page.total_pages] }
    assert_equal [[4], 2], Shelf.numbers(7, total_count: 4).page(2).per(3).then { |page| [page.to_a, page.total_pages] }
    assert_equal [[3, 4], 2], Shelf.numbers(7, limit: 2, offset: 2).then { |page| [page.to_a, page.current_page] }
  end

  test "a window with no size, or before the first" do
    assert_equal 25, Shelf.numbers(30).page(1).limit(nil).size
    before = Shelf.numbers(3, limit: 2, offset: -1)
    assert_equal [[3], 1, true, nil], [before.to_a, before.current_page, before.first_page?, before.prev_page]
  end

  test "a page is its own list" do
    rows = [1, 2, 3]
    page = Kaminari.paginate_array(rows, total_count: 30)
    rows << 4
    page.to_a.clear
    assert_equal [1, 2, 3], page.to_a
  end

  test "no rows a page" do
    assert_equal [], Shelf.numbers(7).page(1).per(0).to_a
    assert_raises(Kaminari::ZeroPerPageOperation) { Shelf.numbers(7).page(1).per(0).total_pages }
  end
end
"##;
