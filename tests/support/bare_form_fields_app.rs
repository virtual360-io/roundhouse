//! `text_field :book, :title` with no builder: the page's `@book`, an `object:` or nothing gives the value. Expected
//! values: Rails 8.1.4.

use super::emit_and_run::{Overlay, empty_app};

pub const TEST: &str = "test/controllers/books_controller_test.rb";

pub fn app() -> Overlay {
    empty_app()
        .write("config/routes.rb", "Rails.application.routes.draw do\n  get \"/books\", to: \"books#index\"\nend\n")
        .write("db/schema.rb", SCHEMA)
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n")
        .write("app/models/book.rb", "class Book < ApplicationRecord\n  validates :title, presence: true\nend\n")
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n")
        .write("app/controllers/books_controller.rb", CONTROLLER)
        .write("app/views/books/index.html.erb", PAGE)
        .write("app/views/books/_line.html.erb", LINE)
        .write(TEST, ANSWERS)
}

const SCHEMA: &str = r##"ActiveRecord::Schema.define(version: 1) do
  create_table "books" do |t|
    t.string "title"
    t.string "kind"
    t.integer "pages"
    t.boolean "lent"
    t.date "due"
  end
end
"##;

const CONTROLLER: &str = r##"class BooksController < ApplicationController
  def index
    @book = Book.new(title: "a<b", kind: "new", pages: 12, lent: true, due: Date.new(2026, 5, 4))
    @blank = Book.new
    @blank.valid?
    @other = params[:other] ? Book.new(title: "o") : nil
  end
end
"##;

const PAGE: &str = r##"<p><%= text_field :book, :title %></p>
<p><%= text_field "book", "title", class: "k", size: 5 %></p>
<p><%= text_field :other, :title %></p>
<p><%= text_field :query, :word, value: params[:word] %></p>
<p><%= text_field "query[lines]", :note, value: "x" %></p>
<p><%= text_field nil, :word, value: "w" %></p>
<p><%= text_field "", :word %></p>
<p><%= text_field "query", :title, object: @book %></p>
<p><%= hidden_field :book, :pages, id: nil, autocomplete: "off" %></p>
<p><%= number_field :book, :pages, in: 1..50 %></p>
<p><%= text_area :book, :title, rows: 3 %></p>
<p><%= password_field :book, :title %></p>
<p><%= email_field :query, :mail, placeholder: "m" %></p>
<p><%= date_field :book, :due %></p>
<p><%= file_field :book, :scan %></p>
<p><%= radio_button :book, :kind, "new" %><%= radio_button "book", :kind, "old", class: "r" %></p>
<p><%= radio_button "query[kind]", :mode, "a", checked: true %></p>
<p><%= check_box :book, :lent, { class: "c", autocomplete: "off" }, "yes", "no" %></p>
<p><%= label :book, :title %><%= label :query, :word, "W", class: "x" %></p>
<p><%= label :book, :kind do %><b>K</b><% end %></p>
<p><%= select :book, :kind, [["Old", "old"], ["New", "new"]], include_blank: true %></p>
<p><%= select "query", "kind", [["Old", "old"], ["New", "new"]], selected: "old" %></p>
<p><%= text_field :blank, :title %></p>
<p><%= content_tag(:u, text_field(:book, :title)) %></p>
<p><%= content_tag(:u) { text_field(:other, :title) } %></p>
<p><% kept = text_field(:book, :kind) %><%= kept %>!<%= kept %></p>
<p><%= params[:other] ? text_field(:other, :title) : "none" %></p>
<p><%= fields_for "", @book do |f| %><%= f.label :title %><%= f.text_field :title %><%= f.check_box :lent %><%= f.radio_button :kind, "new" %><% end %></p>
<p><%= text_field "book[]", :title %></p>
<p><%= text_field :book, :title, object: @other %></p>
<p><%= text_field :query, :title, object: false %></p>
<%= render "line", at: 3, group: "query" %>
"##;

const LINE: &str = r##"<p><%= text_field "query[#{at}]", :note, value: at %></p>
<p><%= label "query[#{at}][x]", :note, "N" %><%= text_field "#{group}[x]", :note %></p>
"##;

const ANSWERS: &str = r##"require "test_helper"

class BooksControllerTest < ActionDispatch::IntegrationTest
  test "each field" do
    get "/books", params: { word: "q&" }
    assert_response :success
    rows = response.body.gsub(' autocomplete="off"', "").scan(/<p>(.*?)<\/p>/m).flatten
    rows.map { |row| row.gsub("</option>\n", "</option>") }.zip(WANT).each { |row, want| assert_equal want, row }
    assert_equal WANT.size, rows.size
  end

  test "a record that is there or not" do
    get "/books", params: { other: "1" }
    rows = response.body.scan(/<p>(.*?)<\/p>/m).flatten
    assert_equal OTHER, rows[2]
    assert_equal "<u>#{OTHER}</u>", rows[24]
    assert_equal OTHER, rows[26]
  end

  OTHER = '<input type="text" value="o" name="other[title]" id="other_title" />'

  WANT = [
    '<input type="text" value="a&lt;b" name="book[title]" id="book_title" />',
    '<input class="k" size="5" type="text" value="a&lt;b" name="book[title]" id="book_title" />',
    '<input type="text" name="other[title]" id="other_title" />',
    '<input value="q&amp;" type="text" name="query[word]" id="query_word" />',
    '<input value="x" type="text" name="query[lines][note]" id="query_lines_note" />',
    '<input value="w" type="text" name="word" id="word" />',
    '<input type="text" name="word" id="word" />',
    '<input type="text" value="a&lt;b" name="query[title]" id="query_title" />',
    '<input type="hidden" value="12" name="book[pages]" />',
    '<input min="1" max="50" type="number" value="12" name="book[pages]" id="book_pages" />',
    "<textarea rows=\"3\" name=\"book[title]\" id=\"book_title\">\na&lt;b</textarea>",
    '<input type="password" name="book[title]" id="book_title" />',
    '<input placeholder="m" type="email" name="query[mail]" id="query_mail" />',
    '<input value="2026-05-04" type="date" name="book[due]" id="book_due" />',
    '<input type="file" name="book[scan]" id="book_scan" />',
    '<input type="radio" value="new" checked="checked" name="book[kind]" id="book_kind_new" /><input class="r" type="radio" value="old" name="book[kind]" id="book_kind_old" />',
    '<input type="radio" value="a" checked="checked" name="query[kind][mode]" id="query_kind_mode_a" />',
    '<input name="book[lent]" type="hidden" value="no" /><input class="c" type="checkbox" value="yes" checked="checked" name="book[lent]" id="book_lent" />',
    '<label for="book_title">Title</label><label class="x" for="query_word">W</label>',
    '<label for="book_kind"><b>K</b></label>',
    "<select name=\"book[kind]\" id=\"book_kind\"><option value=\"\" label=\" \"></option><option value=\"old\">Old</option><option selected=\"selected\" value=\"new\">New</option></select>",
    "<select name=\"query[kind]\" id=\"query_kind\"><option selected=\"selected\" value=\"old\">Old</option><option value=\"new\">New</option></select>",
    '<div class="field_with_errors"><input type="text" name="blank[title]" id="blank_title" /></div>',
    '<u><input type="text" value="a&lt;b" name="book[title]" id="book_title" /></u>',
    '<u><input type="text" name="other[title]" id="other_title" /></u>',
    '<input type="text" value="new" name="book[kind]" id="book_kind" />!<input type="text" value="new" name="book[kind]" id="book_kind" />',
    'none',
    '<label for="title">Title</label><input type="text" value="a&lt;b" name="title" id="title" /><input name="lent" type="hidden" value="0" /><input type="checkbox" value="1" checked="checked" name="lent" id="lent" /><input type="radio" value="new" checked="checked" name="kind" id="kind_new" />',
    '<input type="text" value="a&lt;b" name="book[][title]" id="book__title" />',
    '<input type="text" value="a&lt;b" name="book[title]" id="book_title" />',
    '<input type="text" name="query[title]" id="query_title" />',
    '<input value="3" type="text" name="query[3][note]" id="query_3_note" />',
    '<label for="query_3_x_note">N</label><input type="text" name="query[x][note]" id="query_x_note" />'
  ]
end
"##;
