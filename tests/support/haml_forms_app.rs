//! HAML's rarer forms (attributes over several lines, `(…)` attributes, `&`/`!`/`==`, filters, a block closed by the line
//! after it). The test passes on Rails 8.1.4 with haml 7.5.2.

use super::emit_and_run::{Overlay, empty_app};

pub const TEST: &str = "test/controllers/loans_controller_test.rb";

pub fn app() -> Overlay {
    empty_app()
        .write("config/routes.rb", ROUTES)
        .write("db/schema.rb", SCHEMA)
        .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n")
        .write("app/models/loan.rb", "class Loan < ApplicationRecord\nend\n")
        .write("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n")
        .write("app/controllers/loans_controller.rb", CONTROLLER)
        .write("app/views/loans/index.html.haml", INDEX)
        .write(TEST, ANSWERS)
}

const ROUTES: &str = r##"Rails.application.routes.draw do
  get "/loans", to: "loans#index"
end
"##;

const SCHEMA: &str = r##"ActiveRecord::Schema.define(version: 1) do
  create_table "loans" do |t|
    t.string "name"
  end
end
"##;

const CONTROLLER: &str = r##"class LoansController < ApplicationController
  def index
    @n = 3
    @tag = "<i>"
    @loans = [1, 2]
    @loan = Loan.new
    @who = "<w>"
    @first = { data: { id: 1 } }
    @rest = { data: { id: 2, x_y: 3 } }
  end
end
"##;

const INDEX: &str = r##"%h1 a
%a{ href: "/x",
  class: "y" } go
%h1 b
%i.info{ title: 'one two
three' }
%h1 c
%div{ "data-q": {
  a: 1, # it's one
  b: [2]
}.to_json }
  %b in
%h1 d
%i{ title: "a } b" } x
%h1 e
%p{
  title: "t",
  id: "i"
}= @n + 1
%h1 f
%ul
  - @loans.each do |loan|
  - days = loan * 2
  - late = days if days > 2
    %li= [loan, days, late].inspect
%h1 g
%a(href="/x" title="a b#{@n}") go
%b(title=@n) y
%i.k(lang="a"
  class="b") z
%u(href="/x"){ title: "t" } w
%h1 h
\= not code
\%p text
\\ two
\#{@n}
%h1 i
&nbsp;
& a < b
& #{@tag}
! <b>#{@tag}</b>
%h1 j
%p&= @tag
%p!= @tag
%p& #{@tag}
%p! #{@tag}
&= @tag
!= @tag
%h1 k
%p== n #{@tag}
== n #{@tag}
!== n #{@tag}
%h1 l
%p= [1, |
  2, |
  3].inspect |
%b x
%h1 m
:plain
  a <b>
  %p #{@tag}
%b x
%h1 n
:javascript
  var a = "#{@n}";

  if (a) {
    b("<i>");
  }
%b x
%h1 o
:css
  a { b: c }
:escaped
  a <b>
%h1 p
/ hi there
/
  %i y
/[if IE]
  %i z
%h1 q
.md:flex.a@b x
!!! XML
%br/
%h1 r
:ruby
  t = <<~T
    a
      b
  T
%pre= t.inspect
%h1 s
%a{ href: 'x', # it's here
  title: 'y' } # not one
%i{ title: "a
  # b
  c", lang: %q(d # e) }
%h1 t
%p(class="")
%h1 u
%i{ { a: 1 }, title: @n }
%i{ @n > 1 ? { b: 2 } : { c: 3 } }
%i.d[@loan]
%h1 v
%p{ title: %q|a,b| }
%p{title:"x",lang:"y"}
%p{ class: %w[col-#{7}] }
%p{ data: {}, aria: {} }
%p{ @first, @rest }
%p{ @first, @rest, { data: { id: 4 } } }
:plain
  hello #@who &
:escaped
  A & #@who #{@who}
"##;

const ANSWERS: &str = r##"require "test_helper"

class LoansControllerTest < ActionDispatch::IntegrationTest
  test "each form" do
    get "/loans"
    assert_response :success
    forms = response.body[/<h1>.*(?=<\/body>|\z)/m].split("<h1>").drop(1)
    assert_equal [
      "a</h1>\n<a class=\"y\" href=\"/x\">go</a>\n",
      "b</h1>\n<i class=\"info\" title=\"one two\nthree\"></i>\n",
      "c</h1>\n<div data-q=\"{&quot;a&quot;:1,&quot;b&quot;:[2]}\">\n<b>in</b>\n</div>\n",
      "d</h1>\n<i title=\"a } b\">x</i>\n",
      "e</h1>\n<p id=\"i\" title=\"t\">4</p>\n",
      "f</h1>\n<ul>\n<li>[1, 2, nil]</li>\n<li>[2, 4, 4]</li>\n</ul>\n",
      "g</h1>\n<a href=\"/x\" title=\"a b3\">go</a>\n<b title=\"3\">y</b>\n<i class=\"k b\" lang=\"a\">z</i>\n<u href=\"/x\" title=\"t\">w</u>\n",
      "h</h1>\n= not code\n%p text\n\\ two\n3\n",
      "i</h1>\n&nbsp;\na < b\n&lt;i&gt;\n<b><i></b>\n",
      "j</h1>\n<p>&lt;i&gt;</p>\n<p><i></p>\n<p>&lt;i&gt;</p>\n<p><i></p>\n&lt;i&gt;\n<i>\n",
      "k</h1>\n<p>n &lt;i&gt;</p>\nn &lt;i&gt;\nn <i>\n",
      "l</h1>\n<p>[1, 2, 3]</p>\n<b>x</b>\n",
      "m</h1>\na <b>\n%p <i>\n\n<b>x</b>\n",
      "n</h1>\n<script>\n  var a = \"3\";\n  \n  if (a) {\n    b(\"<i>\");\n  }\n</script>\n<b>x</b>\n",
      "o</h1>\n<style>\n  a { b: c }\n</style>\na &lt;b&gt;\n",
      "p</h1>\n<!-- hi there -->\n<!--\n<i>y</i>\n-->\n<!--[if IE]>\n<i>z</i>\n<![endif]-->\n",
      "q</h1>\n<div class=\"md:flex a@b\">x</div>\n<br>\n",
      "r</h1>\n<pre>&quot;a\\n  b\\n&quot;</pre>\n",
      "s</h1>\n<a href=\"x\" title=\"y\">\# not one</a>\n<i lang=\"d \# e\" title=\"a\n\# b\nc\"></i>\n",
      "t</h1>\n<p class=\"\"></p>\n",
      "u</h1>\n<i a=\"1\" title=\"3\"></i>\n<i b=\"2\"></i>\n<i class=\"d loan\" id=\"loan_new\"></i>\n",
      "v</h1>\n<p title=\"a,b\"></p>\n<p lang=\"y\" title=\"x\"></p>\n<p class=\"col-\#{7}\"></p>\n<p></p>\n<p data-id=\"[1, 2]\" data-x-y=\"3\"></p>\n<p data-id=\"[1, 2, 4]\" data-x-y=\"3\"></p>\nhello <w> &\n\nA &amp; &lt;w&gt; &lt;w&gt;\n"
    ], forms
  end
end
"##;
