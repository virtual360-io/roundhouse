//! `book_counter` in a partial shown for each of a list. Expected values: Rails 8.1.4.

use super::emit_and_run::{Overlay, empty_app};

pub const TEST: &str = "test/controllers/shelves_controller_test.rb";

pub fn app() -> Overlay {
    empty_app()
        .write("config/routes.rb", "Rails.application.routes.draw do\n  get \"/shelves\", to: \"shelves#index\"\nend\n")
        .write("db/schema.rb", SCHEMA)
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n")
        .write("app/models/book.rb", "class Book < ApplicationRecord\nend\n")
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n")
        .write("app/controllers/shelves_controller.rb", CONTROLLER)
        .write("app/views/shelves/index.html.erb", INDEX)
        .write("app/views/shelves/_book.html.erb", BOOK)
        .write("app/views/shelves/_word.html.erb", WORD)
        .write("app/views/books/_book.html.erb", "<s><%= book_counter %><%= book.title %></s>\n")
        .write(TEST, ANSWERS)
}

const SCHEMA: &str = r##"ActiveRecord::Schema.define(version: 1) do
  create_table "books" do |t|
    t.string "title"
  end
end
"##;

const CONTROLLER: &str = r##"class ShelvesController < ApplicationController
  def index
    @books = Book.order(:title)
    @recent = Book.order(:title)
  end
end
"##;

const INDEX: &str = r##"<div><%= render partial: "book", collection: @books, locals: { mark: "#" } %></div>
<div><%= render partial: "shelves/word", collection: ["a", "<b>"], as: :item %></div>
<div><%= content_tag(:u, render(partial: "word", collection: ["c"], as: :item)) %></div>
<div><% seen = [] %><%= render partial: "word", collection: ["a", "b"], as: :item, locals: { tip: (seen << "x").size } %><%= seen.size %></div>
<div><% item = "outer" %><%= render partial: "word", collection: ["a", "b"], as: :item, locals: { tip: item } %></div>
<div><%= render(partial: "word", collection: [], as: :item) || "none" %></div>
<div><%= content_tag(:u, render(partial: "word", collection: [], as: :item) || "none") %></div>
<div><%= content_tag(:u, render(partial: "word", collection: ["d"], as: :item) || "none") %></div>
<div><%= content_tag(:u, render(partial: "word", collection: [], as: :item) || "<none>") %></div>
<div><%= render partial: "books/book", collection: @books %>!<%= render @books %>!<%= render(@books) || "no books" %>!<%= render @recent %></div>
"##;

const BOOK: &str = r##"<p><%= mark %><%= book_counter + 1 %> <%= book.title %><%= " last" if book_counter + 1 == @books.size %></p>
"##;

const WORD: &str = r##"<i class="<%= item_counter.even? ? "e" : "o" %>"><%= item %><%= local_assigns[:tip] %></i>"##;

const ANSWERS: &str = r##"require "test_helper"

class ShelvesControllerTest < ActionDispatch::IntegrationTest
  def shown = response.body.scan(/<div>(.*?)<\/div>/m).flatten.map { |s| s.delete("\n") }

  test "each element knows its place" do
    Book.create!(title: "Emma")
    Book.create!(title: "Dune")
    get "/shelves"
    assert_equal ["<p>#1 Dune</p><p>#2 Emma last</p>", '<i class="e">a</i><i class="o">&lt;b&gt;</i>', '<u><i class="e">c</i></u>'] + WORDS, shown
  end

  test "an empty list shows nothing" do
    get "/shelves"
    assert_equal ["", "!!no books!"], [shown.first, shown.last]
  end

  WORDS = [
    '<i class="e">a1</i><i class="o">b1</i>1',
    '<i class="e">aouter</i><i class="o">bouter</i>',
    "none",
    "<u>none</u>",
    '<u><i class="e">d</i></u>',
    "<u>&lt;none&gt;</u>",
    "<s>0Dune</s><s>1Emma</s>!<s>0Dune</s><s>1Emma</s>!<s>0Dune</s><s>1Emma</s>!<s>0Dune</s><s>1Emma</s>"
  ]
end
"##;
