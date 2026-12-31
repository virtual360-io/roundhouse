//! Kaminari's links to the pages beside the one shown, and its caption. The test passes on Rails 8.1.4 with kaminari 1.2.2.

use super::emit_and_run::{Overlay, empty_app};

pub const TEST: &str = "test/controllers/shelves_controller_test.rb";
const LOCK: &str = "GEM\n  remote: https://rubygems.org/\n  specs:\n    kaminari (1.2.2)\n      kaminari-core (= 1.2.2)\n    kaminari-core (1.2.2)\n\nPLATFORMS\n  ruby\n\nDEPENDENCIES\n  kaminari\n";

pub fn app() -> Overlay {
    empty_app()
        .write("Gemfile.lock", LOCK)
        .write("config/routes.rb", ROUTES)
        .write("db/schema.rb", SCHEMA)
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n")
        .write("app/models/book_shelf.rb", "class BookShelf < ApplicationRecord\nend\n")
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n")
        .write("app/controllers/shelves_controller.rb", CONTROLLER)
        .write("app/views/shelves/index.html.erb", INDEX)
        .write("app/views/shelves/names.html.erb", NAMES)
        .write(TEST, ANSWERS)
}

const ROUTES: &str = r##"Rails.application.routes.draw do
  get "/shelves", to: "shelves#index"
  get "/shelves/names", to: "shelves#names"
end
"##;

const SCHEMA: &str = r##"ActiveRecord::Schema.define(version: 1) do
  create_table "book_shelves" do |t|
    t.string "name"
  end
end
"##;

const CONTROLLER: &str = r##"class ShelvesController < ApplicationController
  def index
    @shelves = BookShelf.order(:id).page(params[:page]).per(2)
  end

  def names
    @names = Kaminari.paginate_array(BookShelf.order(:id).pluck(:name)).page(params[:page]).per(2)
  end
end
"##;

const INDEX: &str = r##"<p><%= link_to_prev_page @shelves, "Back" %>|<%= link_to_next_page @shelves, "On" %></p>
<p><%= link_to_previous_page @shelves, "<b>", class: "p", rel: "external", params: { sort: "name", commit: "go" } %>|<%= link_to_next_page @shelves, raw("<b>On</b>"), class: "n", data: { id: 1 }, param_name: "at" %></p>
<p><%= next_page_path(@shelves) %>|<%= prev_page_path @shelves %>|<%= path_to_next_page(@shelves, params: { a: "1" }) %>|<%= next_page_url @shelves %>|<%= previous_page_url(@shelves).inspect %></p>
<p><%= rel_next_prev_link_tags @shelves %></p>
<p><%= page_entries_info @shelves, entry_name: "box" %></p>
<p><%= page_entries_info @shelves, entry_name: params[:kind] || "<i>" %></p>
<p><% if next_page_path(@shelves) %>more<% else %>done<% end %></p>
<p><%= content_tag(:span, link_to_next_page(@shelves, "On")) %></p>
"##;

const NAMES: &str = r##"<p><%= link_to_prev_page @names, "Back" %>|<%= link_to_next_page @names, "On", rel: nil %></p>
<p><%= page_entries_info @names, entry_name: "name" %></p>
"##;

const ANSWERS: &str = r##"require "test_helper"

class ShelvesControllerTest < ActionDispatch::IntegrationTest
  def rows(path, **params)
    get path, params: params
    response.body.scan(/<p>(.*?)<\/p>/m).flatten
  end

  def shelves(count)
    count.times { |n| BookShelf.create!(name: "s#{n}") }
  end

  test "nothing to go to" do
    assert_equal ["|", "|", "||||nil", "", "No boxes found", "No <i>s found", "done", "<span></span>"], rows("/shelves")
    assert_equal ["|", "No names found"], rows("/shelves/names")
    shelves(1)
    assert_equal ["Displaying <b>1</b> box", "Displaying <b>1</b> <i>"], rows("/shelves")[4, 2]
    shelves(1)
    assert_equal ["Displaying <b>all 2</b> boxes", "Displaying <b>all 2</b> pens"], rows("/shelves", kind: "pen")[4, 2]
    assert_equal ["|", "Displaying <b>all 2</b> names"], rows("/shelves/names")
  end

  test "the page after the first" do
    shelves(6)
    assert_equal [
      '|<a rel="next" href="/shelves?page=2&amp;q=a%26b">On</a>',
      '|<a class="n" data-id="1" rel="next" href="/shelves?at=2&amp;q=a%26b"><b>On</b></a>',
      '/shelves?page=2&amp;q=a%26b||/shelves?a=1&amp;page=2&amp;q=a%26b|http://www.example.com/shelves?page=2&amp;q=a%26b|nil',
      '<link rel="next" href="/shelves?page=2&q=a%26b">',
      "Displaying boxes <b>1&nbsp;-&nbsp;2</b> of <b>6</b> in total",
      "Displaying <i>s <b>1&nbsp;-&nbsp;2</b> of <b>6</b> in total",
      "more",
      '<span><a rel="next" href="/shelves?page=2&amp;q=a%26b">On</a></span>'
    ], rows("/shelves", q: "a&b")
  end

  test "a page between two" do
    shelves(6)
    assert_equal [
      '<a rel="prev" href="/shelves?q=a%26b">Back</a>|<a rel="next" href="/shelves?page=3&amp;q=a%26b">On</a>',
      '<a class="p" rel="external" href="/shelves?commit=go&amp;q=a%26b&amp;sort=name">&lt;b&gt;</a>|<a class="n" data-id="1" rel="next" href="/shelves?at=3&amp;page=2&amp;q=a%26b"><b>On</b></a>',
      '/shelves?page=3&amp;q=a%26b|/shelves?q=a%26b|/shelves?a=1&amp;page=3&amp;q=a%26b|http://www.example.com/shelves?page=3&amp;q=a%26b|&quot;http://www.example.com/shelves?q=a%26b&quot;',
      '<link rel="next" href="/shelves?page=3&q=a%26b"><link rel="prev" href="/shelves?q=a%26b">'
    ], rows("/shelves", page: 2, q: "a&b", commit: "x").first(4)
    assert_equal ['<a rel="prev" href="/shelves/names">Back</a>|<a rel="next" href="/shelves/names?page=3">On</a>', "Displaying names <b>3&nbsp;-&nbsp;4</b> of <b>6</b> in total"], rows("/shelves/names", page: 2)
  end

  test "the last page, and one past it" do
    shelves(5)
    last = rows("/shelves", page: 3)
    assert_equal ['<a rel="prev" href="/shelves?page=2">Back</a>|', '<link rel="prev" href="/shelves?page=2">', "Displaying box <b>5&nbsp;-&nbsp;5</b> of <b>5</b> in total", "done"], last.values_at(0, 3, 4, 6)
    assert_equal ["|", "||||nil", "", "Displaying boxes <b>17&nbsp;-&nbsp;16</b> of <b>5</b> in total", "done"], rows("/shelves", page: 9).values_at(0, 2, 3, 4, 6)
  end
end
"##;
