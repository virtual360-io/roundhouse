use super::formless_fields_for_app::{TEST, app};

#[test]
fn fields_for_outside_a_form_names_and_fills_its_fields() {
    app().run_test(TEST).assert_passes();
}

/// An option, and the page's variable a name alone reads, were a call no method answers, with nothing reported.
#[test]
fn what_it_does_not_write_is_reported() {
    for call in [
        "fields_for :card, @cards.first, index: 3",
        "fields_for :loan",
        "fields_for :loan, Loan.find_by(name: \"n\")",
        "fields_for nil, @cards.first",
    ] {
        let page = format!("<%= {call} do |f| %><%= f.text_field :id %><% end %><%= @loan.name %>");
        let (_emitted, errors) = app().write("app/views/loans/new.html.erb", &page).emit(roundhouse::project::BuildTarget::Ruby);
        assert!(errors.iter().any(|e| e.contains("fields_for")), "{call}: {errors:?}");
    }
}

const HANDED_PAGE: &str = r##"<% @cards.each_with_index do |card, i| %><%= fields_for "loan[cards_attributes][#{i}]", card do |f| %><%= render "loans/card", f: f %><p><%= f.label :tag1, "T" %></p><% end %><% end %>
"##;

/// One builder inside another of the same name, each handed on, and a block that binds the name for its own.
const HANDED_TWICE: &str = r##"<%= fields_for :outer, @cards.first do |f| %><%= fields_for :inner, @cards.last do |f| %><%= render "loans/card", f: f %><% end %><%= render "loans/card", f: f %><% end %>
"##;

/// The inner one on the outer builder, which nothing numbered.
const HANDED_ON_ITS_OWN: &str = r##"<%= fields_for :outer, @cards.first do |f| %><%= f.fields_for :inner, @cards.last do |f| %><%= render "loans/card", f: f %><% end %><%= render "loans/card", f: f %><% end %>
"##;

/// Three of one name, each with a field after the one inside it, and the outer builder read in the inner one's arguments.
const THREE_DEEP: &str = r##"<%= form_with(model: @loan, url: "/loans") do |f| %><%= f.fields_for :a, @cards.first do |f| %><%= f.fields_for :b, @cards.last do |f| %><%= f.text_field :tag1 %><% end %><%= f.text_field :tag1 %><%= f.fields_for :c, f.object do |f| %><%= render "loans/card", f: f %><% end %><% end %><%= f.text_field :name %><% end %>
"##;

const REBOUND: &str = r##"<%= fields_for :card, @cards.first do |f| %><% ["x"].each do |f| %><i><%= f %></i><% end %><%= f.text_field :tag1 %><% end %>
"##;

const HANDED: &str = r##"require "test_helper"

class LoansControllerTest < ActionDispatch::IntegrationTest
  test "a partial is handed the builder" do
    Card.delete_all
    get "/loans/new"
    assert_response :success
    assert_equal 2, response.body.scan(/name="loan\[cards_attributes\]\[\d\]\[tag1\]"/).size
    assert_includes response.body, 'id="loan_cards_attributes_0_tag1"'
    assert_includes response.body, 'value="a&amp;b"'
    assert_equal 2, response.body.scan(/<label for="loan_cards_attributes_\d_tag1">T<\/label>/).size
  end
end
"##;

#[test]
fn its_builder_is_handed_to_a_partial() {
    let handed = || {
        app()
            .write("app/views/loans/new.html.erb", HANDED_PAGE)
            .write("app/views/loans/_card.html.erb", "<p><%= f.text_field :tag1, class: \"k\" %></p>\n")
            .write(TEST, HANDED)
    };
    handed().run_test(TEST).assert_passes();
    let (_emitted, errors) = handed().emit(roundhouse::project::BuildTarget::Spinel);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn builders_of_one_name_are_told_apart() {
    let page = |page: &str, wanted: &str| {
        let test = HANDED.split("  test ").next().unwrap().to_owned()
            + "  test \"the page\" do\n    get \"/loans/new\"\n    assert_equal %w["
            + wanted
            + "], response.body.scan(/name=\"([\\w\\[\\]]+\\[tag1\\])\"/).flatten\n  end\nend\n";
        app()
            .write("app/views/loans/new.html.erb", page)
            .write("app/views/loans/_card.html.erb", "<p><%= f.text_field :tag1, class: \"k\" %></p>\n")
            .write(TEST, &test)
    };
    page(HANDED_TWICE, "inner[tag1] outer[tag1]").run_test(TEST).assert_passes();
    page(HANDED_ON_ITS_OWN, "outer[inner][tag1] outer[tag1]").run_test(TEST).assert_passes();
    page(REBOUND, "card[tag1]").run_test(TEST).assert_passes();
    let (_emitted, errors) = page(REBOUND, "card[tag1]").emit(roundhouse::project::BuildTarget::Spinel);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn each_builder_of_one_name_reads_its_own_record() {
    let test = "require \"test_helper\"\n\nclass LoansControllerTest < ActionDispatch::IntegrationTest\n  test \"values\" do\n    Card.delete_all\n    get \"/loans/new\"\n    assert_response :success\n    fields = response.body.scan(/<input[^>]*type=\"text\"[^>]*>/).map { |tag| [tag[/name=\"([^\"]*)\"/, 1], tag[/value=\"([^\"]*)\"/, 1].to_s] }\n    assert_equal [[\"loan[a][b][tag1]\", \"\"], [\"loan[a][tag1]\", \"a&amp;b\"], [\"loan[a][c][tag1]\", \"a&amp;b\"], [\"loan[name]\", \"n\"]], fields\n  end\nend\n";
    app()
        .write("app/views/loans/new.html.erb", THREE_DEEP)
        .write("app/views/loans/_card.html.erb", "<p><%= f.text_field :tag1, class: \"k\" %></p>\n")
        .write(TEST, test)
        .run_test(TEST)
        .assert_passes();
}
