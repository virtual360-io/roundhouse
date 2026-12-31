# frozen_string_literal: true

# kaminari 1.2.2's `Kaminari.paginate_array`: a page of a loaded Array.
module Kaminari
  class ZeroPerPageOperation < ZeroDivisionError
  end

  def self.paginate_array(array, limit: nil, offset: nil, total_count: nil, padding: nil)
    PaginatableArray.new(array, limit: limit, offset: offset, total_count: total_count, padding: padding)
  end

  # Not the gem's Array subclass: Spinel compiles no subclass of a built-in.
  class PaginatableArray
    include Enumerable

    attr_reader :limit_value, :offset_value

    def initialize(original = [], limit: nil, offset: nil, total_count: nil, padding: nil)
      @original = original
      @limit_value = limit.nil? ? Rails.application.default_per_page : limit.to_s.to_i
      @offset_value = offset.to_s.to_i
      @known_total = total_count
      @padding = padding.to_s.to_i
      @paged = !limit.nil? && !offset.nil?
      @items = window(original, @limit_value, @offset_value, total_count)
    end

    def window(original, limit_value, offset_value, known_total)
      return original[offset_value, limit_value] || [] if known_total.nil?
      # A total larger than the Array says the app cut the page itself.
      return original.dup if known_total > original.length
      original.first(known_total)[offset_value, limit_value] || []
    end

    def page(num = 1)
      before = num.to_s.to_i - 1
      before = 0 if before < 0
      offset(@limit_value * before)
    end

    def limit(num)
      PaginatableArray.new(@original, limit: num, offset: @offset_value, total_count: @known_total, padding: @padding)
    end

    def offset(num)
      PaginatableArray.new(@original, limit: @limit_value, offset: num, total_count: @known_total, padding: @padding)
    end

    def per(num)
      paged!("per")
      text = num.to_s
      return self unless text.match?(/^\d/)
      size = text.to_i
      return limit(size) if size == 0
      limit(size).offset(@offset_value / @limit_value * size)
    end

    def padding(num)
      paged!("padding")
      before = num.to_s.to_i
      raise ArgumentError, "padding must not be negative" if before < 0
      # Not the answer's alone: the gem counts it off the page it was asked of, too.
      @padding = before
      PaginatableArray.new(@original, limit: @limit_value, offset: @offset_value + before, total_count: @known_total, padding: before)
    end

    def total_count
      known = @known_total
      known.nil? ? @original.length : known
    end

    def total_pages
      paged!("total_pages")
      if @limit_value == 0
        raise ZeroPerPageOperation, "The number of total pages was incalculable. Perhaps you called .per(0)?"
      end
      counted = total_count - @padding
      counted = 0 if counted < 0
      (counted + @limit_value - 1) / @limit_value
    end

    def current_page
      paged!("current_page")
      raise ZeroPerPageOperation, "Current page was incalculable. Perhaps you called .per(0)?" if @limit_value == 0
      before = @offset_value - @padding
      before = 0 if before < 0
      before / @limit_value + 1
    end

    def next_page
      last_page? || out_of_range? ? nil : current_page + 1
    end

    def prev_page
      first_page? || out_of_range? ? nil : current_page - 1
    end

    def first_page?
      current_page == 1
    end

    def last_page?
      current_page == total_pages
    end

    def out_of_range?
      current_page > total_pages
    end

    def each
      @items.each { |item| yield item }
      @items
    end

    def to_a
      @items.dup
    end

    def to_ary
      @items
    end

    def as_json(options = nil)
      raise NotImplementedError, "as_json(…) of a Kaminari::PaginatableArray" unless options.nil? || options.empty?
      @items
    end

    def size
      @items.length
    end

    def length
      @items.length
    end

    def empty?
      @items.empty?
    end

    def last
      @items.last
    end

    def [](index)
      @items[index]
    end

    def ==(other)
      other.is_a?(PaginatableArray) ? @items == other.to_a : @items == other
    end

    # The gem has these only once `page` or both options set the window.
    def paged!(name)
      raise NoMethodError, "undefined method '#{name}' for an instance of Kaminari::PaginatableArray" unless @paged
    end
  end

  module Helpers
    def self.page_url(path, query, params, param_name, number)
      asked = {}
      query.each { |key, value| asked[key.to_s] = value }
      %w[authenticity_token commit utf8 _method script_name original_script_name].each { |key| asked.delete(key) }
      params.each { |key, value| asked[key.to_s] = value }
      # A list of pages, or a name of nothing, is written by no link here.
      raise ArgumentError, "param_name: #{param_name.to_s.inspect} is not supported" if param_name.to_s.empty? || param_name.to_s.include?("[]")
      asked = with_page(asked, param_name.to_s.delete("]").split("["), number <= 1 ? nil : number)
      # As the router drops them, at the top alone.
      given = {}
      asked.each { |key, value| given[key] = value unless value.nil? }
      text = ActiveSupport.to_query(given)
      text.empty? ? path : "#{path}?#{text}"
    end

    def self.with_page(params, names, number)
      out = {}
      params.each { |key, value| out[key.to_s] = value }
      name = names[0]
      if names.length == 1
        out[name] = number
      else
        inner = out[name]
        out[name] = with_page(inner.is_a?(Hash) ? inner : {}, names[1..], number)
      end
      out
    end

    # What the pagination templates ask (`ingest::kaminari_views`): the pages near the one shown, and their links.
    class Paginator
      attr_reader :total_pages, :per_page, :remote, :number, :window, :left, :right

      def initialize(total_pages, number, per_page, remote, path, query, params, param_name, window, left, right, outer)
        @total_pages = total_pages
        @number = number
        @per_page = per_page
        @remote = remote
        @path = path
        @query = query
        @params = params
        @param_name = param_name.to_s
        @window = window
        # A side of no width takes the outer window's.
        @left = left == 0 ? outer : left
        @right = right == 0 ? outer : right
        @gapped = false
      end

      def many?
        @total_pages > 1
      end

      def current_page
        PageProxy.new(self, @number, false)
      end

      def each_page
        relevant_pages.each { |number| yield PageProxy.new(self, number, @gapped) }
      end

      def relevant_pages
        near = (1..@left + 1).to_a | (@number - @window - 1..@number + @window + 1).to_a | (@total_pages - @right..@total_pages).to_a
        near.sort.reject { |number| number < 1 || number > @total_pages }
      end

      def gap
        @gapped = true
        self
      end

      # The link of a tag, which is then the last one shown.
      def url_of(number)
        @gapped = false
        Helpers.page_url(@path, @query, @params, @param_name, number)
      end
    end

    class PageProxy
      attr_reader :number

      # `truncated`: the gap was the last tag shown as the loop came to the page, whatever is shown since.
      def initialize(paginator, number, truncated)
        @paginator = paginator
        @number = number
        @truncated = truncated
      end

      def current?
        @number == @paginator.number
      end

      def first?
        @number == 1
      end

      def last?
        @number == @paginator.total_pages
      end

      def prev?
        @number == @paginator.number - 1
      end

      def next?
        @number == @paginator.number + 1
      end

      def rel
        if next?
          "next"
        elsif prev?
          "prev"
        end
      end

      def left_outer?
        @number <= @paginator.left
      end

      def right_outer?
        @paginator.total_pages - @number < @paginator.right
      end

      def inside_window?
        (@paginator.number - @number).abs <= @paginator.window
      end

      def single_gap?
        (@number == @paginator.number - @paginator.window - 1 && @number == @paginator.left + 1) ||
          (@number == @paginator.number + @paginator.window + 1 && @number == @paginator.total_pages - @paginator.right)
      end

      def out_of_range?
        @number > @paginator.total_pages
      end

      def was_truncated?
        @truncated
      end

      def display_tag?
        left_outer? || right_outer? || inside_window? || single_gap?
      end

      def to_i
        @number
      end

      def to_s
        @number.to_s
      end

      def +(other)
        @number + other.to_i
      end

      def -(other)
        @number - other.to_i
      end

      def ==(other)
        @number == other.to_i
      end

      def <(other)
        @number < other.to_i
      end

      def >(other)
        @number > other.to_i
      end

      def <=(other)
        @number <= other.to_i
      end

      def >=(other)
        @number >= other.to_i
      end
    end
  end
end
