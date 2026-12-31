use super::render_value_app::{TEST, app};

/// Written before as a call to `render`, which no emitted view answers.
#[test]
fn a_records_partials_are_a_value() {
    app().run_test(TEST).assert_passes();
}

/// Rails answers nil for a rendered list of none; the text here is "".
#[test]
fn a_rendered_list_asked_whether_it_shows_is_reported() {
    let run = app()
        .write("app/views/shelves/index.js.erb", "<% held = render(@books) %><%= held || \"none\" %>\n<%= \"some\" if render(@books) %>\n")
        .run_ruby("puts 1\n");
    assert_eq!(run.errors.iter().filter(|e| e.contains("a rendered list as a condition")).count(), 2, "{:#?}", run.errors);
}

/// A model's own path is not read; a model under another is shown as before.
#[test]
fn a_records_own_path_is_reported() {
    let run = app()
        .write("app/models/shelf.rb", "class Shelf < ApplicationRecord\n  has_many :books\n  def to_partial_path = \"racks/rack\"\nend\n")
        .run_ruby("puts 1\n");
    assert!(run.errors.iter().any(|e| e.contains("to_partial_path")), "{:#?}", run.errors);
    let run = app()
        .write("db/schema.rb", "ActiveRecord::Schema.define(version: 1) do\n  create_table \"shelves\" do |t|\n    t.string \"name\"\n  end\n  create_table \"books\" do |t|\n    t.string \"title\"\n    t.string \"type\"\n    t.integer \"shelf_id\"\n  end\nend\n")
        .write("app/models/rare_book.rb", "class RareBook < Book\nend\n")
        .write("app/views/rare_books/_rare_book.html.erb", "<u><%= rare_book.title %></u>\n")
        .write("app/controllers/shelves_controller.rb", "class ShelvesController < ApplicationController\n  def index\n    @featured = RareBook.new(title: \"r\")\n  end\nend\n")
        .write("app/views/shelves/index.html.erb", "<p><%= content_tag(:b, render(@featured)) %></p>\n")
        .write("app/views/shelves/index.js.erb", "1\n")
        .write("app/views/books/_book.html.erb", "<i><%= book.title %></i>\n")
        .write(TEST, "require \"test_helper\"\nclass ShelvesControllerTest < ActionDispatch::IntegrationTest\n  test \"rare\" do\n    get \"/shelves\"\n    assert_equal \"<p><b><u>r</u></b></p>\", response.body[/<p>.*<\\/p>/m].delete(\"\\n\")\n  end\nend\n")
        .run_test(TEST);
    run.assert_passes();
}
