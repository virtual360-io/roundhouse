use super::date_select_app::{TEST, app};
use roundhouse::project::BuildTarget;

#[test]
fn date_selects_are_rails() {
    app().run_test(TEST).assert_passes();
}

#[test]
fn a_form_not_written_is_reported() {
    for (name, call) in [
        ("date_select", "f.date_select :due, order: params[:order]"),
        ("date_select", "f.date_select :due, default: 3.days.from_now"),
        ("date_select", "f.date_select :due, include_blank: @loan.due.nil?"),
        ("date_select", "f.date_select :due, month_format_string: \"%{number}\""),
        ("date_select", "f.date_select :due, {}, id: \"x\""),
        ("date_select", "f.date_select :id"),
        ("select_date", "select_date({ year: 2026, month: 1 })"),
        ("select_date", "select_date(@loan.id)"),
        ("select_date", "select_date(@loan.due, use_month_names: [\"I\", \"II\"])"),
    ] {
        let page = format!("<%= form_with model: @loan, url: \"/loans\" do |f| %><%= {call} %><% end %>\n");
        let (_emitted, errors) = app().write("app/views/loans/new.html.erb", &page).write(TEST, "").emit(BuildTarget::Ruby);
        assert!(errors.iter().any(|e| e.contains(name)), "{call}: {errors:#?}");
    }
}

/// The names of the months are the locale's own.
#[test]
fn another_locale_is_reported_where_its_words_are_shown() {
    let locale = "de:\n  date:\n    order: [:day, :month, :year]\n    month_names: [~, Januar, Februar, M\u{e4}rz, April, Mai, Juni, Juli, August, September, Oktober, November, Dezember]\n";
    let emitted = |call: &str| {
        let page = format!("<%= form_with model: @loan, url: \"/loans\" do |f| %><%= {call} %><% end %>\n");
        app()
            .write("config/locales/de.yml", locale)
            .write("config/application.rb", "require_relative \"boot\"\nmodule Shelves\n  class Application < Rails::Application\n    config.i18n.default_locale = :de\n  end\nend\n")
            .write("app/views/loans/new.html.erb", &page)
            .write(TEST, "")
            .emit(BuildTarget::Ruby)
            .1
    };
    assert!(emitted("f.date_select :due").iter().any(|e| e.contains("date_select")));
    assert!(!emitted("f.date_select :due, order: [:year, :month, :day], use_month_numbers: true").iter().any(|e| e.contains("date_select")));
}

/// Rails keeps a date's parts apart, so `slice("due(1i)")` holds one of them.
#[test]
fn a_date_cut_by_its_parts_is_reported() {
    let controller = "class LoansController < ApplicationController\n  def index\n  end\n\n  def new\n    @loan = Loan.new\n  end\n\n  def create\n    loan = Loan.create!(params.require(:loan).permit(:due, :back).slice(\"due(1i)\", \"due(2i)\", \"due(3i)\"))\n    render plain: loan.due.to_s\n  end\nend\n";
    let (_emitted, errors) = app().write("app/controllers/loans_controller.rb", controller).write(TEST, "").emit(BuildTarget::Ruby);
    assert!(errors.iter().any(|e| e.contains("date parts")), "{errors:#?}");
}
