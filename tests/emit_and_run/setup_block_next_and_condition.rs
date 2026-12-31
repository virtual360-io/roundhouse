//! `next` in a test class's own `setup do` leaves that block alone, and `setup(if: …, unless: …) do` asks its condition
//! when its turn comes. The class passes on ActiveSupport 8.1.4 too.

use super::emit_and_run;

const FILE: &str = "test/models/setup_blocks_test.rb";

const BLOCKS: &str = r##"require "test_helper"

class SetupBlocksTest < ActiveSupport::TestCase
  setup do
    @seen = [:first]
    next if @seen.size == 1
    @seen << :after_a_taken_next
  end

  setup do
    next unless @seen.size == 1
    @seen << :after_an_untaken_next
  end

  setup do
    if @seen.include?(:first)
      @seen << :inside_an_if
      next
    end
    @seen << :after_the_if
  end

  setup do
    [1, 2, 3].each do |n|
      next if n == 2
      @seen << n
    end
  end

  setup(if: -> { false }) { @seen << :if_false }
  setup(if: -> { @seen.size == 5 }) { @seen << :if_true }
  setup(unless: :already?) { @seen << :unless_true }
  setup(if: :already?, unless: -> { @seen.include?(:never) }) { @seen << :both }
  setup(if: [:already?, -> { false }]) { @seen << :not_all }
  setup(if: ->(test) { test.already? }) do
    next if @seen.include?(:first)
    @seen << :next_under_a_condition
  end

  def already? = @seen.include?(:if_true)

  test "each block ends on its own" do
    assert_equal [:first, :after_an_untaken_next, :inside_an_if, 1, 3, :if_true, :both], @seen
  end
end
"##;

#[test]
fn a_setup_block_ends_at_its_next_and_asks_its_condition() {
    emit_and_run::real_blog().write(FILE, BLOCKS).run_test(FILE).assert_passes();
}

#[test]
fn a_setup_block_on_the_shared_base_asks_its_condition() {
    emit_and_run::real_blog()
        .edit(
            "test/test_helper.rb",
            "class TestCase\n",
            "class TestCase\n    setup { @seen = [] }\n    setup(if: -> { false }) { @seen << :no }\n    setup(unless: -> { false }) { @seen << :yes }\n",
        )
        .write(
            FILE,
            "require \"test_helper\"\n\nclass SetupBlocksTest < ActiveSupport::TestCase\n  test \"the base's\" do\n    assert_equal [:yes], @seen\n  end\nend\n",
        )
        .run_test(FILE)
        .assert_passes();
}
