# frozen_string_literal: true

# In place of haml's own helper: `render_haml` answers what an app's page answers whose template is the test's. The
# templates of a whole test file are compiled as one app, so its tests run twice, the first time to say what they are.

require "fileutils"
require "json"
require "minitest/spec"
require "open3"
require "tmpdir"

module Haml
  class Engine; end
  class Filters; end
  class Error < StandardError; end
  class SyntaxError < Error; end

  module Util
    def self.escape_html(text) = text.to_s.gsub(/['"&<>]/, "'" => "&#39;", '"' => "&quot;", "&" => "&amp;", "<" => "&lt;", ">" => "&gt;")
  end
end

class String
  def unindent
    indent = lines.reject { |line| line.strip.empty? }.map { |line| line[/\A[ \t]*/].size }.min || 0
    gsub(/^[ \t]{0,#{indent}}/, "")
  end
end

module CompiledPages
  # A page the compiler reports, or an option an app doesn't render with.
  class Refused < StandardError; end

  class << self
    attr_reader :found

    def render(haml, options)
      if found
        found << [haml, options]
        return ""
      end
      pages = (@pages ||= compile)
      page = pages.fetch([haml, options]) { raise Refused, "a template only this run renders" }
      raise Refused, page if page.is_a?(String)
      page.call
    end

    private

    def compile
      @found = []
      Minitest::Runnable.runnables.each { |tests| tests.runnable_methods.each { |name| tests.new(name).run } }
      templates, @found = @found.uniq, nil
      sources = templates.map { |haml, options| source(haml, options) }
      app = Dir.mktmpdir("haml-pages")
      write(app, sources)
      out, status = Open3.capture2e(ENV.fetch("UPSTREAM_SUITE_ROUNDHOUSE"), "--target", "ruby", "--survey", "--allow-unsupported", "-o", "#{app}/out", app)
      abort "compiling the pages failed\n#{out}" unless status.success?
      told = Hash.new { |pages, page| pages[page] = [] }
      gap = nil
      out.each_line do |line|
        gap = line if line.start_with?("  [")
        page = line[%r{pages/p(\d+)\.html}, 1]
        told[page] << (line.include?(": note[") ? "" : line.start_with?(" ") ? gap : line) if page
      end
      told.each_value { |lines| lines.reject!(&:empty?) }
      sources.each_index do |i|
        told[i.to_s] << "the page does not parse" unless parses?("#{app}/out/app/views/pages/p#{i}.rb")
      end
      require "#{app}/out/boot"
      templates.zip(sources).each_with_index.to_h do |(template, text), i|
        refusal = text.is_a?(Symbol) ? text.to_s : told[i.to_s].grep(/\[\d+×\]|error|does not parse/).first
        [template, refusal || -> { ::Views::Pages.public_send("p#{i}") }]
      end
    ensure
      at_exit { FileUtils.remove_entry(app) } if app
    end

    # Rails' handler sets no option but the capture, which is how a page is compiled here.
    def source(haml, options)
      options = options.except(:disable_capture)
      locals = options.delete(:locals) || {}
      return :"rendered with #{options.keys.join(", ")}" unless options.empty?

      locals.map { |name, value| "- #{name} = #{written(value)}\n" }.join + haml
    end

    def written(value) = value.is_a?(Struct) ? "#{value.class}.new(#{value.to_a.map(&:inspect).join(", ")})" : value.inspect

    def parses?(path)
      return true unless File.exist?(path)

      RubyVM::InstructionSequence.compile_file(path)
      true
    rescue ::SyntaxError
      File.write(path, "module Views\n  module Pages\n  end\nend\n")
      false
    end

    def write(app, sources)
      { "config/routes.rb" => "Rails.application.routes.draw do\n#{sources.each_index.map { |i| "  get \"/p#{i}\", to: \"pages#p#{i}\"\n" }.join}end\n",
        "db/schema.rb" => "ActiveRecord::Schema.define(version: 1) do\nend\n",
        "app/controllers/application_controller.rb" => "class ApplicationController < ActionController::Base\nend\n",
        "app/controllers/pages_controller.rb" => "class PagesController < ApplicationController\n#{sources.each_index.map { |i| "  def p#{i}; end\n" }.join}end\n",
        "app/models/application_record.rb" => "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n",
      }.merge(sources.each_with_index.reject { |s, _| s.is_a?(Symbol) }.to_h { |s, i| ["app/views/pages/p#{i}.html.haml", s] }).each do |path, text|
        FileUtils.mkdir_p(File.dirname("#{app}/#{path}"))
        File.write("#{app}/#{path}", text)
      end
    end
  end

  # The first run asks for templates, not answers.
  module Assertions
    def assert(test, message = nil)
      CompiledPages.found ? true : super
    end
  end
  Minitest::Test.prepend(Assertions)
end

module RenderHelper
  ANSWERS = JSON.parse(File.read(File.expand_path("haml_answers.json", __dir__)))

  def assert_render(expected, haml, options = {})
    assert_equal expected, render_haml(haml, options)
  end

  # Upstream compares the gem with itself, here with what the gem answered (`scripts/haml-answers`).
  def assert_haml(haml, options = {})
    assert_equal ANSWERS.fetch([haml, options].inspect), render_haml(haml, options)
  end

  def render_haml(haml, options = {})
    CompiledPages.render(haml, options)
  end

  def render_hash(hash) = Haml::Util.escape_html(hash)
end
