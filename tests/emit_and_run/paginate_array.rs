use super::paginate_array_app::{TEST, app};
use roundhouse::project::BuildTarget;

#[test]
fn a_page_of_an_array_answers_as_kaminari() {
    app().run_test(TEST).assert_passes();
}

#[test]
fn strict_targets_report_it() {
    let (_emitted, errors) = app().emit(BuildTarget::Rust);
    assert!(
        errors.iter().any(|e| e.contains("Kaminari.paginate_array")),
        "{errors:#?}"
    );
}

#[test]
fn max_paginates_per_is_reported() {
    let model = "class Shelf < ApplicationRecord\n  def self.labels(page, per)\n    Kaminari.paginate_array([1, 2]).page(page).per(per).max_paginates_per(1)\n  end\nend\n";
    let (_emitted, errors) = app()
        .write("app/models/shelf.rb", model)
        .write(TEST, "")
        .emit(BuildTarget::Ruby);
    assert!(errors.iter().any(|e| e.contains("max_paginates_per")), "{errors:?}");
}

#[test]
fn a_rooted_name_takes_the_runtime_too() {
    let model = "class Shelf < ApplicationRecord\n  def self.labels\n    ::Kaminari.paginate_array([1, 2, 3]).page(2).per(2).to_a\n  end\nend\n";
    let test = "require \"test_helper\"\n\nclass ShelfTest < ActiveSupport::TestCase\n  test \"a page\" do\n    assert_equal [3], Shelf.labels\n  end\nend\n";
    app()
        .write("app/models/shelf.rb", model)
        .write("app/controllers/shelves_controller.rb", "class ShelvesController < ApplicationController\n  def index\n    render plain: \"\"\n  end\nend\n")
        .write("app/views/shelves/index.html.erb", "x")
        .write("app/views/shelves/_pages.html.erb", "x")
        .write(TEST, "")
        .write("test/models/shelf_test.rb", test)
        .run_test("test/models/shelf_test.rb")
        .assert_passes();
}
