//! `render f` of a form's builder shows `_form` with the builder as `form`. Expected values: Rails 8.1.4.

use super::emit_and_run::{Overlay, empty_app};

pub const TEST: &str = "test/controllers/books_controller_test.rb";

pub fn app() -> Overlay {
    empty_app()
        .write("config/routes.rb", "Rails.application.routes.draw do\n  resources :books\nend\n")
        .write("db/schema.rb", SCHEMA)
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n")
        .write("app/models/book.rb", "class Book < ApplicationRecord\nend\n")
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n")
        .write("app/controllers/books_controller.rb", CONTROLLER)
        .write("app/views/books/new.html.erb", NEW)
        .write("app/views/books/index.html.erb", INDEX)
        .write("app/views/books/_form.html.erb", FORM)
        .write(TEST, ANSWERS)
}

const SCHEMA: &str = r##"ActiveRecord::Schema.define(version: 1) do
  create_table "books" do |t|
    t.string "title"
  end
end
"##;

const CONTROLLER: &str = r##"class BooksController < ApplicationController
  def index
    @book = Book.new(title: "Dune")
  end

  def new
    @book = Book.new(title: "Emma")
  end
end
"##;

const NEW: &str = r##"<%= form_with model: @book do |f| %>
  <p><%= render f %></p>
<% end %>
"##;

const INDEX: &str = r##"<%= form_with model: @book do |form| %>
  <p><%= render form, note: "n" %></p>
<% end %>
"##;

const FORM: &str = r##"<%= form.text_field :title %><%= local_assigns[:note] %>"##;

const ANSWERS: &str = r##"require "test_helper"

class BooksControllerTest < ActionDispatch::IntegrationTest
  def rows = response.body.scan(/<p>(.*?)<\/p>/m).flatten.map(&:strip)

  test "a builder shows its form" do
    get "/books/new"
    assert_equal ['<input type="text" value="Emma" name="book[title]" id="book_title" />'], rows
  end

  test "locals go with it" do
    get "/books"
    assert_equal ['<input type="text" value="Dune" name="book[title]" id="book_title" />n'], rows
  end
end
"##;
