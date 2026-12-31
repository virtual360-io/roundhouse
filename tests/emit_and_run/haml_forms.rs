use super::haml_forms_app::{TEST, app};
use roundhouse::project::BuildTarget;

#[test]
fn hamls_forms_answer_as_the_gem_does() {
    app().run_test(TEST).assert_passes();
}

/// Haml writes the name as given, so this one part isn't its answer: a key a request sends could open an attribute.
#[test]
fn a_name_that_would_end_early_is_escaped() {
    let test = r##"require "test_helper"

class LoansControllerTest < ActionDispatch::IntegrationTest
  test "names" do
    get "/loans", params: { k: "x onmouseover=go() z>" }
    assert_equal ["<p @click=\"a\" x_onmouseover_go___z_=\"v\"></p>", "<p :to.sync=\"b\" data-x_onmouseover_go___z_=\"v\"></p>"].sort_by(&:size),
                 response.body.scan(/<p.*<\/p>/).sort_by(&:size)
    assert_includes response.body, '<i class="kept_loan" id="kept_loan_new"></i>'
    assert_includes response.body, '<b data-a="1"></b>'
  end
end
"##;
    app()
        .write("app/models/loan.rb", "class Loan < ApplicationRecord\n  def haml_object_ref\n    \"kept_loan\"\n  end\nend\n")
        .write(
            "app/views/loans/index.html.haml",
            "%p{ params[:k] => \"v\", \"@click\" => \"a\" }\n%p{ data: { params[:k] => \"v\" }, \":to.sync\" => \"b\" }\n%i[Loan.new]\n- own = { a: 1 }\n- own[:own] = own\n%b{ data: own }\n",
        )
        .write(TEST, test)
        .run_test(TEST)
        .assert_passes();
}

/// Their runtime writes a list as its text.
#[test]
fn a_target_without_hamls_runtime_reports_what_needs_it() {
    let reported = |page: &str| {
        let errors = app().write("app/views/loans/index.html.haml", page).emit(BuildTarget::Rust).1;
        errors.iter().filter(|e| e.contains("haml attributes")).count()
    };
    assert_eq!(reported("- list = [\"a\", \"b\"]\n%p{ title: list }\n"), 1);
    assert_eq!(reported("%p{ data: { a: { b: 1 } } }\n"), 1);
    assert_eq!(reported("%i[Loan.new]\n"), 1);
    let written = app().write("app/views/loans/index.html.haml", "%p{ data: {}, aria: {}, title: \"t\" }\n").emit(BuildTarget::Rust).1;
    assert!(!written.iter().any(|e| e.contains("index.html.haml")), "{written:#?}");
}
