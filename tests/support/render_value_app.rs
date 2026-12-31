//! `j render(@shelf)`, `content_tag(:div, render(@books))`: a record's or a list's partials as a value. The test passes on
//! Rails 8.1.4.

use super::emit_and_run::{Overlay, empty_app};

pub const TEST: &str = "test/controllers/shelves_controller_test.rb";

pub fn app() -> Overlay {
    empty_app()
        .write("config/routes.rb", "Rails.application.routes.draw do\n  get \"/shelves\", to: \"shelves#index\"\nend\n")
        .write("db/schema.rb", SCHEMA)
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n")
        .write("app/models/shelf.rb", "class Shelf < ApplicationRecord\n  has_many :books\nend\n")
        .write("app/models/book.rb", "class Book < ApplicationRecord\n  belongs_to :shelf\nend\n")
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n")
        .write("app/controllers/shelves_controller.rb", CONTROLLER)
        .write("app/views/shelves/index.html.erb", PAGE)
        .write("app/views/shelves/index.js.erb", SCRIPT)
        .write("app/views/shelves/_shelf.html.erb", "<b title=\"<%= local_assigns[:tip] %>\"><%= shelf.name %></b>\n")
        .write("app/views/books/_book.html.erb", "<i><%= book.title %><%= @mark %></i>\n")
        .write(TEST, ANSWERS)
}

const SCHEMA: &str = r##"ActiveRecord::Schema.define(version: 1) do
  create_table "shelves" do |t|
    t.string "name"
  end
  create_table "books" do |t|
    t.string "title"
    t.integer "shelf_id"
  end
end
"##;

const CONTROLLER: &str = r##"class ShelvesController < ApplicationController
  def index
    @shelf = Shelf.first
    @books = @shelf.books
    @featured = @shelf.books.first
    @recent = @shelf.books
    @mark = "<"
    respond_to do |format|
      format.html
      format.js
    end
  end
end
"##;

const PAGE: &str = r##"<p>a<%= content_tag(:div, render(@shelf), class: "c") %></p>
<p>b<%= content_tag(:div, render(@books), class: "c") %></p>
<p>c<%= raw(render(@books)) %></p>
<p>d<%= content_tag(:div, params[:on] ? render(@books) : "<none>") %></p>
<p>e<% list = render(@books) %><%= list %>!<%= list %></p>
<p>f<%= link_to render(@shelf), "/shelves" %></p>
<p>g<%= content_tag(:div) { render(@shelf.books.order(title: :desc)) } %></p>
<p>h<%= render @featured %></p>
<p>i<%= render @recent %></p>
<p>j<%= render @featured.shelf, tip: "t" %></p>
<p>k<% held = render(@books) %><%= content_tag(:div, held) %></p>
<p>l<% said = render(@shelf) %><% said.sub!("title", params[:on].to_s) %><%= said %></p>
"##;

const SCRIPT: &str = r##"a("<%= j render(@shelf) %>");
b("<%= j render(@books) %>");
c("<%= escape_javascript(render(@shelf.books.order(title: :desc))) %>");
d("<%= j(params[:on] ? render(@books) : "<none>") %>");
e("<%= j render(partial: "books/book", collection: @books) %>");
f("<%= j render(@shelf, tip: "t") %>");
g("<%= j(render(@shelf.books)) if params[:on] %>");
h("<%= j(content_tag(:u, render(@books))) %>");
i("<%= j render(@featured) %>");
j("<%= j render(@recent) %>");
k("<% held = render(@books) %><%= j held %>");
l("<%= content_tag(:div, j(params[:on] ? "<" : ">")) %>");
"##;

const ANSWERS: &str = r##"require "test_helper"

class ShelvesControllerTest < ActionDispatch::IntegrationTest
  setup do
    shelf = Shelf.create!(name: "<s>")
    Book.create!(title: "a'", shelf_id: shelf.id)
    Book.create!(title: "b", shelf_id: shelf.id)
  end

  def page(url)
    get url
    assert_response :success
    response.body.scan(/<p>(.*?)<\/p>/m).flatten.map { |text| text.delete("\n") }
  end

  def script(on)
    get "/shelves.js", params: { on: on }, xhr: true
    assert_response :success
    response.body.lines
  end

  test "in a page" do
    two = "<i>a&#39;&lt;</i><i>b&lt;</i>"
    rows = [
      'a<div class="c"><b title="">&lt;s&gt;</b></div>',
      "b<div class=\"c\">#{two}</div>",
      "c#{two}",
      "d<div>#{two}</div>",
      "e#{two}!#{two}",
      'f<a href="/shelves"><b title="">&lt;s&gt;</b></a>',
      "g<div><i>b&lt;</i><i>a&#39;&lt;</i></div>",
      "h<i>a&#39;&lt;</i>",
      "i#{two}",
      'j<b title="t">&lt;s&gt;</b>',
      "k<div>#{two}</div>",
      "l&lt;b 1=&quot;&quot;&gt;&amp;lt;s&amp;gt;&lt;/b&gt;"
    ]
    assert_equal rows, page("/shelves?on=1")
    rows[3] = "d<div>&lt;none&gt;</div>"
    rows[11] = "l&lt;b =&quot;&quot;&gt;&amp;lt;s&amp;gt;&lt;/b&gt;"
    assert_equal rows, page("/shelves")
  end

  test "in a script" do
    two = '<i>a&#39;&lt;<\/i>\n<i>b&lt;<\/i>\n'
    rows = [
      "a(\"<b title=\\\"\\\">&lt;s&gt;<\\/b>\\n\");\n",
      "b(\"#{two}\");\n",
      "c(\"<i>b&lt;<\\/i>\\n<i>a&#39;&lt;<\\/i>\\n\");\n",
      "d(\"#{two}\");\n",
      "e(\"#{two}\");\n",
      "f(\"<b title=\\\"t\\\">&lt;s&gt;<\\/b>\\n\");\n",
      "g(\"#{two}\");\n",
      "h(\"<u>#{two}<\\/u>\");\n",
      "i(\"<i>a&#39;&lt;<\\/i>\\n\");\n",
      "j(\"#{two}\");\n",
      "k(\"#{two}\");\n",
      "l(\"<div>&lt;</div>\");\n"
    ]
    assert_equal rows, script("1")
    rows[3] = "d(\"&lt;none&gt;\");\n"
    rows[6] = "g(\"\");\n"
    rows[11] = "l(\"<div>&gt;</div>\");\n"
    assert_equal rows, script(nil)
  end
end
"##;
