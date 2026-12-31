# frozen_string_literal: true

# In place of upstream's helper, which boots an app on the gem and runs on test-unit.
require "active_support/all"

module Rails
  Settings = Struct.new(:default_per_page)
  def self.application = @application ||= Settings.new(25)
end

load File.join(ENV.fetch("UPSTREAM_SUITE_RUNTIME"), "gems/kaminari/kaminari.rb")

class ActiveSupport::TestCase
  alias assert_raise assert_raises

  # test-unit's nested case has the outer one's setup, and not its tests.
  def self.sub_test_case(description, &block)
    outer = name
    Class.new(self) do
      define_singleton_method(:name) { "#{outer} #{description}" }
      define_singleton_method(:to_s) { name }
      define_singleton_method(:runnable_methods) { public_instance_methods(false).grep(/\Atest_/).map(&:to_s) }
      class_eval(&block)
    end
  end
end
