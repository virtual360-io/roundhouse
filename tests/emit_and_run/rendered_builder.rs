use super::rendered_builder_app::{TEST, app};

#[test]
fn a_rendered_builder_shows_its_form() {
    app().run_test(TEST).assert_passes();
}

/// Rails' builder object, which Spinel's fields_for has none of.
#[test]
fn so_does_a_nested_one() {
    let page = "<%= form_with model: @book do |form| %>\n  <%= form.fields_for :copy do |copy| %>\n    <p><%= render copy, note: \"c\" %></p>\n  <% end %>\n<% end %>\n";
    let test = "require \"test_helper\"\n\nclass BooksControllerTest < ActionDispatch::IntegrationTest\n  test \"nested\" do\n    get \"/books\"\n    assert_includes response.body, '<p><input type=\"text\" name=\"book[copy][title]\" id=\"book_copy_title\" />c</p>'\n  end\nend\n";
    app().write("app/views/books/index.html.erb", page).write(TEST, test).run_test(TEST).assert_passes();
}
