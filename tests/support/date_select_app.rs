//! `form.date_select` and `select_date`. The test passes on Rails 8.1.4.

use super::emit_and_run::{Overlay, empty_app};

pub const TEST: &str = "test/controllers/loans_controller_test.rb";

pub fn app() -> Overlay {
    empty_app()
        .write("config/routes.rb", ROUTES)
        .write("db/schema.rb", SCHEMA)
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n")
        .write("app/models/loan.rb", "class Loan < ApplicationRecord\n  validates :back, presence: true, on: :late\nend\n")
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\n  skip_forgery_protection\nend\n")
        .write("app/controllers/loans_controller.rb", CONTROLLER)
        .write("app/views/loans/new.html.erb", NEW)
        .write("app/views/loans/index.html.erb", INDEX)
        .write(TEST, ANSWERS)
}

const ROUTES: &str = r##"Rails.application.routes.draw do
  resources :loans, only: [:index, :new, :create]
end
"##;

const SCHEMA: &str = r##"ActiveRecord::Schema.define(version: 1) do
  create_table "loans" do |t|
    t.date "due"
    t.date "back"
    t.datetime "read_at"
  end
end
"##;

const CONTROLLER: &str = r##"class LoansController < ApplicationController
  def index
    @day = params[:day] ? Date.new(2026, 3, 31) : nil
    @at = Time.utc(2025, 12, 1, 23, 5)
  end

  def new
    @loan = Loan.new(due: Date.new(2026, 5, 4), read_at: Time.utc(2024, 2, 29, 8, 0))
    @loan.valid?(:late) if params[:check]
    @first = params[:first]&.to_i
    @space = params[:space] || "desk"
  end

  def create
    loan = case params[:cut]
    when "slice" then Loan.create!(loan_params.slice(:back))
    when "except" then Loan.create!(loan_params.except(:due))
    else Loan.create!(loan_params)
    end
    render plain: "#{loan.due}|#{loan.back}"
  end

  private

  def loan_params = params.require(:loan).permit(:due, :back)
end
"##;

const NEW: &str = r##"<%= form_with model: @loan, url: "/loans" do |f| %>
<p><%= f.date_select :due %></p>
<p><%= f.date_select :back, { include_blank: true, start_year: 2020, end_year: 2022 }, { class: "d", data: { k: 1 } } %></p>
<p><%= f.date_select :back, prompt: true, start_year: 2022, end_year: 2020, order: [:day, :month, :year] %></p>
<p><%= f.date_select :due, discard_day: true, use_month_numbers: true, start_year: 2026, end_year: 2026 %></p>
<p><%= f.date_select :due, { order: [:month, :year], use_short_month: true, date_separator: " / " }, disabled: true %></p>
<p><%= f.date_select :read_at, add_month_numbers: true, start_year: 2024, end_year: 2024, prompt: "Pick <one>" %></p>
<p><%= f.date_select "due", discard_month: true, start_year: 2026, end_year: 2026 %></p>
<p><%= f.date_select :due, discard_year: true, use_two_digit_numbers: true %></p>
<p><%= f.date_select :back, discard_day: true, discard_year: true, include_blank: true %></p>
<p><%= f.fields_for :card, @loan do |g| %><%= g.date_select :due, start_year: @loan.due.year, end_year: 2026, order: [:year] %><% end %></p>
<p><%= f.date_select :back, prompt: "", start_year: @first, end_year: 2026 %></p>
<% end %>
<%= form_with model: @loan, url: "/loans", namespace: @space do |f| %>
<p><%= f.date_select :due, start_year: 2026, end_year: 2026 %></p>
<p><%= f.text_field :id %></p>
<% end %>
"##;

const INDEX: &str = r##"<p><%= select_date @at, start_year: 2025, end_year: 2026 %></p>
<p><%= select_date(@day, { discard_day: true, start_year: 2026, end_year: 2026 }, { class: "m" }) %></p>
<p><%= select_date @at, prefix: "from", order: [:day, :month, :year], start_year: 2025, end_year: 2025 %></p>
<p><%= select_date(@at, start_year: 2025, end_year: 2025) + "&" %></p>
<p><%= link_to("a", "/loans") + "<&>" %></p>
<p><%= select_date @at, order: [:year], start_year: params[:from].to_i, end_year: 2 %></p>
<p><%= select_date Date.new(10000, 1, 1), start_year: 10000, end_year: 10001 %></p>
"##;

const ANSWERS: &str = r##"require "test_helper"

class LoansControllerTest < ActionDispatch::IntegrationTest
  # What is around the selects, then each select's id, name, attributes, first and last option, and the chosen one.
  def rows(path)
    get path
    response.body.scan(/<p>(.*?)<\/p>/m).flatten.map do |row|
      selects = row.scan(/<select id="([^"]*)" name="([^"]*)"([^>]*)>\n(.*?)<\/select>\n/m).map do |id, name, attrs, body|
        options = body.scan(/<option value="([^"]*)"([^>]*)>([^<]*)<\/option>\n/).map { |value, more, text| "#{value}#{more}:#{text}" }
        "#{id} #{name}#{attrs} #{options.first} #{options.last} #{options.size} #{options.grep(/selected/).join}"
      end
      [row.gsub(/<select.*?<\/select>\n/m, "%"), selects]
    end
  end

  def chosen(value, text = value) = "#{value} selected=\"selected\":#{text}"

  test "a form's dates" do
    found = rows("/loans/new")
    assert_equal ["%%%", [
      "loan_due_1i loan[due(1i)] 2021:2021 2031:2031 11 #{chosen(2026)}",
      "loan_due_2i loan[due(2i)] 1:January 12:December 12 #{chosen(5, "May")}",
      "loan_due_3i loan[due(3i)] 1:1 31:31 31 #{chosen(4)}"
    ]], found[0]
    assert_equal ["%%%", [
      "loan_back_1i loan[back(1i)] class=\"d\" data-k=\"1\"  label=\" \": 2022:2022 4 ",
      "loan_back_2i loan[back(2i)] class=\"d\" data-k=\"1\"  label=\" \": 12:December 13 ",
      "loan_back_3i loan[back(3i)] class=\"d\" data-k=\"1\"  label=\" \": 31:31 32 "
    ]], found[1]
    assert_equal ["loan_back_3i loan[back(3i)] :Day 31:31 32 ", "loan_back_2i loan[back(2i)] :Month 12:December 13 ", "loan_back_1i loan[back(1i)] :Year 2020:2020 4 "], found[2][1]
    assert_equal ["%%<input type=\"hidden\" id=\"loan_due_3i\" name=\"loan[due(3i)]\" value=\"1\" autocomplete=\"off\" />\n", [
      "loan_due_1i loan[due(1i)] #{chosen(2026)} #{chosen(2026)} 1 #{chosen(2026)}",
      "loan_due_2i loan[due(2i)] 1:1 12:12 12 #{chosen(5)}"
    ]], found[3]
    assert_equal ["<input type=\"hidden\" id=\"loan_due_3i\" name=\"loan[due(3i)]\" value=\"1\" autocomplete=\"off\" disabled=\"disabled\" />\n% / %", [
      "loan_due_2i loan[due(2i)] disabled=\"disabled\" 1:Jan 12:Dec 12 #{chosen(5, "May")}",
      "loan_due_1i loan[due(1i)] disabled=\"disabled\" 2021:2021 2031:2031 11 #{chosen(2026)}"
    ]], found[4]
    assert_equal [
      "loan_read_at_1i loan[read_at(1i)] :Pick &lt;one&gt; #{chosen(2024)} 2 #{chosen(2024)}",
      "loan_read_at_2i loan[read_at(2i)] :Pick &lt;one&gt; 12:12 - December 13 #{chosen(2, "2 - February")}",
      "loan_read_at_3i loan[read_at(3i)] :Pick &lt;one&gt; 31:31 32 #{chosen(29)}"
    ], found[5][1]
    assert_equal "%<input type=\"hidden\" id=\"loan_due_2i\" name=\"loan[due(2i)]\" value=\"5\" autocomplete=\"off\" />\n<input type=\"hidden\" id=\"loan_due_3i\" name=\"loan[due(3i)]\" value=\"1\" autocomplete=\"off\" />\n", found[6][0]
    assert_equal ["<input type=\"hidden\" id=\"loan_due_1i\" name=\"loan[due(1i)]\" value=\"2026\" autocomplete=\"off\" />\n%%", [
      "loan_due_2i loan[due(2i)] 1:01 12:12 12 #{chosen(5, "05")}",
      "loan_due_3i loan[due(3i)] 1:01 31:31 31 #{chosen(4, "04")}"
    ]], found[7]
    assert_equal "<input type=\"hidden\" id=\"loan_back_1i\" name=\"loan[back(1i)]\" value=\"1\" autocomplete=\"off\" />\n%<input type=\"hidden\" id=\"loan_back_3i\" name=\"loan[back(3i)]\" value=\"1\" autocomplete=\"off\" />\n", found[8][0]
    assert_equal ["loan_card_due_1i loan[card][due(1i)] #{chosen(2026)} #{chosen(2026)} 1 #{chosen(2026)}"], found[9][1]
    years = Date.today.year - 5
    assert_equal ["loan_back_1i loan[back(1i)] : 2026:2026 #{2026 - years + 2} ", "loan_back_2i loan[back(2i)] : 12:December 13 ", "loan_back_3i loan[back(3i)] : 31:31 32 "], found[10][1]
    assert_equal %w[desk_loan_due_1i desk_loan_due_2i desk_loan_due_3i], found[11][1].map { |select| select.split.first }
    assert_equal "shelf_loan_due_1i", rows("/loans/new?space=shelf&first=2025")[11][1][0].split.first
    assert_includes response.body, '<p><input type="text" name="loan[id]" id="shelf_loan_id" /></p>'
    assert_equal "loan_back_1i loan[back(1i)] : 2026:2026 3 ", rows("/loans/new?first=2025")[10][1][0]
  end

  test "a field with errors" do
    get "/loans/new", params: { check: "1" }
    assert_equal 4, response.body.scan(/<p><div class="field_with_errors">(?:<select|<input)/).size
  end

  test "a date of the page's own" do
    found = rows("/loans")
    december = chosen(12, "December")
    assert_equal ["%%%", [
      "date_year date[year] 2025 selected=\"selected\":2025 2026:2026 2 #{chosen(2025)}",
      "date_month date[month] 1:January #{december} 12 #{december}",
      "date_day date[day] #{chosen(1)} 31:31 31 #{chosen(1)}"
    ]], found[0]
    assert_equal ["%%<input type=\"hidden\" id=\"date_day\" name=\"date[day]\" value=\"1\" autocomplete=\"off\" />\n", [
      "date_year date[year] class=\"m\" 2026:2026 2026:2026 1 ",
      "date_month date[month] class=\"m\" 1:January 12:December 12 "
    ]], found[1]
    assert_equal %w[from_day from_month from_year], found[2][1].map { |select| select.split.first }
    assert_equal ["%%%&amp;", 3], [found[3][0], found[3][1].size]
    assert_equal "date_year date[year] 10000 selected=\"selected\":10000 10001:10001 2 #{chosen(10000)}", found[6][1][0]
    assert_equal "date_year date[year] 0:0 2:2 3 ", found[5][1][0]
    assert_equal '<a href="/loans">a</a>&lt;&amp;&gt;', found[4][0]
    assert_equal "date_month date[month] class=\"m\" 1:January 12:December 12 #{chosen(3, "March")}", rows("/loans?day=1")[1][1][1]
  end

  test "the parts come back as a date" do
    post "/loans", params: { loan: { "due(1i)" => "2026", "due(2i)" => "5", "due(3i)" => "4", "back(1i)" => "", "back(2i)" => "", "back(3i)" => "" } }
    assert_equal "2026-05-04|", response.body
  end

  # `due(1i)` and its like go by their own names, which `due` is none of.
  test "a date is neither picked nor left out by its name" do
    sent = { "due(1i)" => "", "due(2i)" => "", "due(3i)" => "", "back(1i)" => "2026", "back(2i)" => "5", "back(3i)" => "4" }
    post "/loans", params: { cut: "slice", loan: sent }
    assert_equal "|", response.body
    post "/loans", params: { cut: "except", loan: sent.merge("due(1i)" => "2026", "due(2i)" => "6", "due(3i)" => "7") }
    assert_equal "2026-06-07|2026-05-04", response.body
    post "/loans", params: { cut: "slice", loan: { back: "2026-01-02", due: "2026-01-01" } }
    assert_equal "|2026-01-02", response.body
    post "/loans", params: { cut: "except", loan: { back: "2026-01-02", due: "2026-01-01" } }
    assert_equal "|2026-01-02", response.body
  end
end
"##;
