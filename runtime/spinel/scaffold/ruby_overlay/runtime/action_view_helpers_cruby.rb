# frozen_string_literal: true
# CRuby-only spellings of five shared ViewHelpers hot paths.
#
# The shared bodies are written in the one shape every target emitter
# lowers (see the comments on `boolean_attr?` and `needs_url_escape?`
# in action_view/view_helpers.rb): `||` chains of `==` / `include?`, and
# `out = out + ...` concatenation. Under CRuby those are 45 comparisons
# per attribute, 32 scans per URL value, and a new String per attribute
# appended; every sidebar room link goes through them all. Same output.
module ActionView
  module ViewHelpers
    # Rails' BOOLEAN_ATTRIBUTES — the shared `boolean_attr?` chain, as a set.
    BOOLEAN_ATTRIBUTE_SET = %w[
      allowfullscreen allowpaymentrequest async autofocus autoplay checked
      compact controls declare default defaultchecked defaultmuted
      defaultselected defer disabled enabled formnovalidate hidden
      indeterminate inert ismap itemscope loop multiple muted nohref
      nomodule noresize noshade novalidate nowrap open pauseonexit
      playsinline pubdate readonly required reversed scoped seamless
      selected sortable truespeed typemustmatch visible
    ].to_h { |name| [name, true] }.freeze

    def self.boolean_attr?(name)
      BOOLEAN_ATTRIBUTE_SET.key?(name)
    end

    # One scan with the pattern the gsub that follows uses.
    def self.needs_url_escape?(s)
      s.match?(URL_ESCAPE_PATTERN)
    end

    # The shared `xml_name_escape`'s rule, with anchored regexps the
    # shared body cannot use (its patterns are the shared constants): a
    # valid name answers after one `match?` and no new String.
    XML_NAME_SAFE = /\A[@:A-Z_a-z][@:A-Z_a-z.0-9-]*\z/
    XML_NAME_BLANK = /\A[\t\n\x0b\f\r ]*\z/

    def self.xml_name_escape(name)
      return name if name.match?(XML_NAME_SAFE)
      return "" if name.match?(XML_NAME_BLANK)
      name[0].gsub(XML_NAME_INVALID_START, "_") + name[1..].gsub(XML_NAME_INVALID_CHAR, "_")
    end

    # The shared `escape_segment`'s bytes: the unreserved ones, the
    # sub-delims, `:` and `@` as they are, every other byte as `%XX`.
    # A segment with nothing to escape (an id, a signed id) is one copy;
    # the rest is one `gsub` over the bytes, where the shared body adds two
    # new Strings per byte.
    SEGMENT_PLAIN = /\A[0-9A-Za-z\-._~!$&'()*+,;=:@]*\z/
    SEGMENT_ESCAPED_BYTE = /[^0-9A-Za-z\-._~!$&'()*+,;=:@]/n
    SEGMENT_PERCENT = (0..255).map { |b| format("%%%02X", b).freeze }.freeze

    def self.escape_segment(s)
      return "" if s.empty?
      # A plain String copy, as the shared body answers, even for a subclass in (an html_safe buffer stays unsafe).
      return String.new(s).force_encoding(Encoding::UTF_8) if s.ascii_only? && s.match?(SEGMENT_PLAIN)
      s.b.gsub(SEGMENT_ESCAPED_BYTE) { |byte| SEGMENT_PERCENT[byte.ord] }.force_encoding(Encoding::UTF_8)
    end

    # An attribute's escaped name depends on its key alone, and an app writes
    # the same few names on every row: each is kept, per key, in a frozen Hash
    # that a miss replaces whole (a lost race only recomputes), up to
    # ATTRIBUTE_NAMES_CAP keys. Only Symbols and UTF-8 or ASCII Strings are
    # kept; a String key is copied frozen, so a caller changing its own
    # String afterwards meets a miss, not the old name. Only such a key is
    # looked up: a String subclass equal to a kept key is a Hash hit by
    # content, and its own `to_s` names it.
    ATTRIBUTE_NAMES_CAP = 512

    def self.attribute_name_key?(k)
      k.instance_of?(Symbol) || (k.instance_of?(String) && (k.encoding == Encoding::UTF_8 || k.ascii_only?))
    end

    def self.attribute_name(k)
      kept = attribute_name_key?(k)
      names = @rh_attribute_names
      if kept
        name = names && names[k]
        return name unless name.nil?
      end
      name = xml_name_escape(k.to_s)
      if kept && (names.nil? || names.size < ATTRIBUTE_NAMES_CAP)
        name = name.frozen? ? name : name.dup.freeze
        @rh_attribute_names = (names || {}).merge((k.is_a?(String) ? k.dup.freeze : k) => name).freeze
      end
      name
    end

    # A nested `data:` / `aria:` name, kept the same way per outer and inner key.
    def self.nested_attribute_name(k, inner_k)
      kept = attribute_name_key?(k) && attribute_name_key?(inner_k)
      names = @rh_nested_attribute_names
      if kept
        inner = names && names[k]
        name = inner && inner[inner_k]
        return name unless name.nil?
      end
      name = xml_name_escape(k.to_s + "-" + inner_k.to_s.tr("_", "-"))
      if kept &&
         (names.nil? || names.size < ATTRIBUTE_NAMES_CAP) && (inner.nil? || inner.size < ATTRIBUTE_NAMES_CAP)
        name = name.frozen? ? name : name.dup.freeze
        kept_inner = (inner || {}).merge((inner_k.is_a?(String) ? inner_k.dup.freeze : inner_k) => name).freeze
        @rh_nested_attribute_names = (names || {}).merge((k.is_a?(String) ? k.dup.freeze : k) => kept_inner).freeze
      end
      name
    end

    def self.render_attrs(attrs)
      return "" if attrs.empty?
      out = +""
      attrs.each do |k, v|
        next if v.nil?
        name = attribute_name(k)
        # A blank name is no attribute, as in the shared body.
        next if name.empty?
        if v.is_a?(Hash) && name == "class"
          out << " class=\"" << html_escape(v.filter_map { |ck, cv| ck.to_s if cv && !ck.to_s.empty? }.join(" ")) << "\""
        elsif v.is_a?(Hash)
          v.each do |inner_k, inner_v|
            next if inner_v.nil?
            inner_name = nested_attribute_name(k, inner_k)
            next if inner_name.empty?
            out << " " << inner_name << "=\"" << html_escape(inner_v.to_s) << "\""
          end
        elsif boolean_attr?(name)
          out << " " << name << "=\"" << name << "\"" unless v == false
        else
          out << " " << name << "=\"" << html_escape(attr_value_text(name, v)) << "\""
        end
      end
      out
    end

    # Dynamic partial/layout/inline rendering on CRuby for runtime `render`
    # calls that static view lowering could not resolve (e.g. splatted locals
    # `render("cards/dataset_spot", **{ card: card }.merge(spot))`, controller
    # `turbo_stream.replace(..., partial: ...)`, or `ActionView::TestCase#render`).
    def self.render_view_dynamic(options = nil, locals_arg = nil, caller_dir: nil, controller: nil, context: nil, **kwargs, &block)
      ctrl = controller || (defined?(ActionController::Current) ? ActionController::Current.controller : nil)
      if options.is_a?(Hash)
        opts = options.merge(kwargs)
        options = nil
      else
        opts = kwargs.dup
      end

      if opts.key?(:inline)
        return render_erb_inline(opts[:inline].to_s, locals: opts[:locals] || {}, context: context, controller: ctrl)
      end

      if options.respond_to?(:render_in)
        view_ctx = context || (defined?(ActionView::Base) ? ActionView::Base.new : self)
        return SafeString.new(options.render_in(view_ctx, &block).to_s)
      end

      path = nil
      locals = {}
      collection = nil
      has_collection = false
      has_object = false
      object_val = nil
      as_name = nil
      spacer_template = nil
      partial_layout = nil
      if options.is_a?(String) || options.is_a?(Symbol)
        path = options.to_s
        locals.merge!(locals_arg) if locals_arg.is_a?(Hash)
        if opts.key?(:locals) && opts[:locals].is_a?(Hash)
          locals.merge!(opts[:locals])
        else
          opts.each { |k, v| locals[k] = v unless k == :formats || k == :variants }
        end
      elsif opts.key?(:partial)
        path = opts[:partial].to_s
        locals.merge!(opts[:locals]) if opts[:locals].is_a?(Hash)
        if opts.key?(:collection)
          has_collection = true
          collection = opts[:collection]
        elsif opts.key?(:object)
          has_object = true
          object_val = opts[:object]
        end
        as_name = opts[:as].to_s if opts.key?(:as) && !opts[:as].nil?
        spacer_template = opts[:spacer_template].to_s if opts.key?(:spacer_template) && !opts[:spacer_template].nil?
        partial_layout = opts[:layout].to_s if opts.key?(:layout) && opts[:layout] && !opts[:layout].to_s.empty?
        opts.each { |k, v| locals[k] = v unless %i[partial locals formats variants object collection as spacer_template layout].include?(k) }
      elsif opts.key?(:layout)
        path = opts[:layout].to_s
        locals.merge!(opts[:locals]) if opts[:locals].is_a?(Hash)
        opts.each { |k, v| locals[k] = v unless %i[layout locals formats variants].include?(k) }
      elsif opts.key?(:template)
        path = opts[:template].to_s
        locals.merge!(opts[:locals]) if opts[:locals].is_a?(Hash)
      elsif opts.key?(:plain)
        return opts[:plain].to_s
      elsif opts.key?(:html)
        return SafeString.new(opts[:html].to_s)
      else
        raise ArgumentError, "render: unsupported dynamic render options #{opts.keys.inspect}"
      end

      path = "#{caller_dir}/#{path}" if caller_dir && !caller_dir.empty? && !path.include?("/")
      mod, meth = resolve_view_method(path)
      local_name = (as_name && !as_name.empty?) ? as_name : path.to_s.split("/").last.to_s.sub(/\A_/, "")
      wrap_layout = if partial_layout
        layout_path = (caller_dir && !caller_dir.empty? && !partial_layout.include?("/")) ? "#{caller_dir}/#{partial_layout}" : partial_layout
        l_mod, l_meth = resolve_view_method(layout_path)
        lambda { |rendered, item_locals| invoke_view_method(l_mod, l_meth, item_locals, ctrl) { SafeString.new(rendered.to_s) } }
      end
      if has_collection
        return SafeString.new("") if collection.nil?
        items = collection.respond_to?(:to_a) ? collection.to_a : Array(collection)
        return SafeString.new("") if items.empty?
        spacer_html = if spacer_template
          sp_path = (caller_dir && !caller_dir.empty? && !spacer_template.include?("/")) ? "#{caller_dir}/#{spacer_template}" : spacer_template
          sp_mod, sp_meth = resolve_view_method(sp_path)
          invoke_view_method(sp_mod, sp_meth, locals, ctrl).to_s
        end
        parts = []
        items.each_with_index do |item, idx|
          item_locals = locals.merge(local_name.to_sym => item, :"#{local_name}_counter" => idx)
          rendered = invoke_view_method(mod, meth, item_locals, ctrl, &block)
          rendered = wrap_layout.call(rendered, item_locals) if wrap_layout
          parts << rendered.to_s
        end
        return SafeString.new(spacer_html ? parts.join(spacer_html) : parts.join)
      end
      if has_object
        locals = locals.merge(local_name.to_sym => object_val)
      end
      rendered = invoke_view_method(mod, meth, locals, ctrl, &block)
      wrap_layout ? wrap_layout.call(rendered, locals) : rendered
    end

    def self.resolve_view_method(path)
      raise NameError, "Views module is not defined" unless defined?(Views)
      segments = path.to_s.split("/").reject(&:empty?)
      leaf = segments.pop.to_s.sub(/\A_/, "")
      mod = Views
      segments.each do |seg|
        const_name = seg.split("_").map { |part| part.empty? ? "" : part[0].upcase + part[1..] }.join
        unless mod.const_defined?(const_name, false)
          raise NameError, "uninitialized constant #{mod}::#{const_name} for view #{path.inspect}"
        end
        mod = mod.const_get(const_name, false)
      end
      meth_name = if mod.respond_to?(leaf)
        leaf.to_sym
      elsif mod.respond_to?("_#{leaf}")
        :"_#{leaf}"
      else
        raise NoMethodError, "undefined view method #{leaf.inspect} on #{mod} for #{path.inspect}"
      end
      [mod, mod.method(meth_name)]
    end

    def self.invoke_view_method(mod, meth, locals, ctrl, &block)
      str_locals = {}
      locals.each { |k, v| str_locals[k.to_s] = v }
      params = meth.parameters
      has_yield_body = params.any? { |_, n| n == :yield_body }
      yielded = (has_yield_body && block) ? block.call : nil

      lookup = lambda do |pname|
        key = pname.to_s
        if str_locals.key?(key)
          [true, str_locals[key]]
        elsif key == "yield_body" && block
          safe_yield = html_safe_value?(yielded) ?
            SafeString.new(yielded.to_s) :
            SafeString.new(html_escape(yielded))
          [true, safe_yield]
        elsif key == "flash" && ctrl && ctrl.respond_to?(:flash)
          [true, ctrl.flash]
        elsif key == "notice" && ctrl && ctrl.respond_to?(:flash)
          [true, ctrl.flash[:notice]]
        elsif key == "alert" && ctrl && ctrl.respond_to?(:flash)
          [true, ctrl.flash[:alert]]
        elsif ctrl && ctrl.instance_variable_defined?(:"@#{key}")
          [true, ctrl.instance_variable_get(:"@#{key}")]
        else
          [false, nil]
        end
      end

      pos_args = []
      pending_opts = []
      kw_args = {}
      has_keyrest = false
      params.each do |kind, pname|
        case kind
        when :req
          pending_opts.each { |_, v| pos_args << v }
          pending_opts.clear
          found, val = lookup.call(pname)
          pos_args << (found ? val : nil)
        when :opt
          pending_opts << lookup.call(pname)
        when :keyreq
          found, val = lookup.call(pname)
          kw_args[pname] = found ? val : nil
        when :key
          found, val = lookup.call(pname)
          kw_args[pname] = val if found
        when :keyrest
          has_keyrest = true
        end
      end
      pending_opts.pop while !pending_opts.empty? && !pending_opts.last[0]
      pending_opts.each { |_, v| pos_args << v }
      if has_keyrest
        known = params.map { |_, n| n.to_s }
        str_locals.each { |k, v| kw_args[k.to_sym] = v unless known.include?(k) }
      end

      result = if kw_args.empty?
        has_yield_body ? mod.public_send(meth.name, *pos_args) : mod.public_send(meth.name, *pos_args, &block)
      else
        has_yield_body ? mod.public_send(meth.name, *pos_args, **kw_args) : mod.public_send(meth.name, *pos_args, **kw_args, &block)
      end
      result.is_a?(SafeString) ? result : SafeString.new(result.to_s)
    end

    def self.html_safe_value?(value)
      value.respond_to?(:html_safe?) && !!value.html_safe?
    end

    def self.erb_escape(value)
      return "" if value.nil?
      return value.to_s if html_safe_value?(value)
      html_escape(value)
    end

    class InlineErbContext
      def initialize(controller = nil)
        @__rh_controller = controller
        if controller
          controller.instance_variables.each do |ivar|
            next if ivar == :@__rh_controller || ivar == :@_rh_erbout
            instance_variable_set(ivar, controller.instance_variable_get(ivar))
          end
        end
      end

      def flash
        @__rh_controller && @__rh_controller.respond_to?(:flash) ? @__rh_controller.flash : {}
      end

      def tag(*args, **kwargs, &block)
        if args.empty? && kwargs.empty? && block.nil?
          ActionView::TagBuilder.new
        else
          ActionView::ViewHelpers.tag(*args, **kwargs, &block)
        end
      end

      def content_tag(name, content_or_options = nil, options = nil, escape = true, &block)
        if block
          body = block.call
          opts = content_or_options.is_a?(Hash) ? content_or_options : {}
          if !escape || ActionView::ViewHelpers.html_safe_value?(body)
            SafeString.new(ActionView::ViewHelpers.content_tag_html(name, body.to_s, opts))
          else
            SafeString.new(ActionView::ViewHelpers.content_tag(name, body, opts))
          end
        else
          opts = options.is_a?(Hash) ? options : {}
          if !escape || ActionView::ViewHelpers.html_safe_value?(content_or_options)
            SafeString.new(ActionView::ViewHelpers.content_tag_html(name, content_or_options.to_s, opts))
          else
            SafeString.new(ActionView::ViewHelpers.content_tag(name, content_or_options, opts))
          end
        end
      end

      def raw(value)
        ActionView::ViewHelpers.raw(value)
      end

      def h(value)
        ActionView::ViewHelpers.html_escape(value)
      end

      def render(options = nil, locals_arg = nil, **kwargs, &block)
        ActionView::ViewHelpers.render_view_dynamic(
          options,
          locals_arg,
          controller: @__rh_controller,
          context: self,
          **kwargs,
          &block
        )
      end

      def method_missing(name, *args, **kwargs, &block)
        if ActionView::ViewHelpers.respond_to?(name)
          ActionView::ViewHelpers.public_send(name, *args, **kwargs, &block)
        elsif defined?(RouteHelpers) && RouteHelpers.respond_to?(name)
          RouteHelpers.public_send(name, *args, **kwargs, &block)
        else
          super
        end
      end

      def respond_to_missing?(name, include_private = false)
        ActionView::ViewHelpers.respond_to?(name) ||
          (defined?(RouteHelpers) && RouteHelpers.respond_to?(name)) ||
          super
      end
    end

    # Build the ERB binding in a helper whose only local is `target` so
    # caller-provided `locals:` cannot shadow `compiled` or `target` inside
    # `render_erb_inline`.
    def self.erb_binding_for(target)
      target.instance_eval { binding }
    end

    def self.render_erb_inline(template, locals: {}, context: nil, controller: nil)
      require "erb"
      rewritten = rewrite_erb_capture_blocks(template)
      compiled = ERB.new(rewritten, trim_mode: "-", eoutvar: "@_rh_erbout").src
      target = context || InlineErbContext.new(controller)
      b = erb_binding_for(target)
      locals.each { |k, v| b.local_variable_set(k.to_sym, v) }
      b.local_variable_set(:_rh_erb_stack, [])
      had_prev = target.instance_variable_defined?(:@_rh_erbout)
      prev_buf = had_prev ? target.instance_variable_get(:@_rh_erbout) : nil
      result = begin
        eval(compiled, b, "(inline erb)")
      ensure
        if had_prev
          target.instance_variable_set(:@_rh_erbout, prev_buf)
        elsif target.instance_variable_defined?(:@_rh_erbout)
          target.remove_instance_variable(:@_rh_erbout)
        end
      end
      SafeString.new(result.to_s)
    end

    # Translate Rails-style `<%= helper ... do %>...<% end %>` into buffer
    # capture blocks and HTML-escape ordinary `<%= expr %>` interpolations
    # (preserving `<%== expr %>` raw output and `SafeString` values) so
    # stdlib `ERB` compiles inline view templates safely.
    def self.rewrite_erb_capture_blocks(src)
      tokens = src.scan(/<%==.*?%>|<%=.*?%>|<%.*?%>|[^<]+|</m)
      out = +""
      stack = []
      tokens.each do |tok|
        trim = tok.end_with?("-%>")
        close_tag = trim ? "-%>" : "%>"
        end_idx = trim ? -4 : -3
        if tok.start_with?("<%==") && tok.end_with?("%>")
          inner = tok[4..end_idx].strip
          out << "<%= (#{inner}).to_s #{close_tag}"
        elsif tok.start_with?("<%=") && tok.end_with?("%>")
          inner = tok[3..end_idx].strip
          if inner.match?(/\bdo(?:\s*\|[^|]*\|)?\z/)
            stack << :capture
            out << "<% @_rh_erbout << ActionView::ViewHelpers.erb_escape((#{inner} _rh_erb_stack.push(@_rh_erbout); @_rh_erbout = +\"\" #{close_tag}"
          else
            out << "<%= ActionView::ViewHelpers.erb_escape((#{inner})) #{close_tag}"
          end
        elsif tok.start_with?("<%") && tok.end_with?("%>") && !tok.start_with?("<%#")
          inner = tok[2..end_idx].strip
          if inner == "end" && !stack.empty?
            kind = stack.pop
            if kind == :capture
              out << "<% _rh_cap = @_rh_erbout; @_rh_erbout = _rh_erb_stack.pop; SafeString.new(_rh_cap); end)) #{close_tag}"
            else
              out << tok
            end
          else
            # Strip quoted literals before counting openers/closers so a
            # self-contained statement (`<% if true; n = 1; end %>`) is not
            # miscounted as an unclosed block scope.
            cleaned = inner.gsub(/"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'/, "")
            opens = cleaned.scan(/\b(?:do|if|unless|case|while|until|for|begin)\b/).length
            closes = cleaned.scan(/\bend\b/).length
            if opens > closes && inner.match?(/\bdo(?:\s*\|[^|]*\|)?\z|\A(?:if|unless|case|while|until|for|begin)\b/)
              (opens - closes).times { stack << :plain }
            end
            out << tok
          end
        else
          out << tok
        end
      end
      out
    end
  end

  # Mixed into every `Views::*` module on CRuby so runtime `render(...)`
  # calls inside lowered templates dispatch to `ActionView::ViewHelpers.render_view_dynamic`.
  module ViewDynamicRender
    def render(options = nil, locals_arg = nil, **kwargs, &block)
      caller_dir = if name && name.start_with?("Views::")
        name.delete_prefix("Views::").split("::").map { |seg|
          seg.gsub(/([A-Z]+)([A-Z][a-z])/, '\1_\2').gsub(/([a-z\d])([A-Z])/, '\1_\2').downcase
        }.join("/")
      end
      ActionView::ViewHelpers.render_view_dynamic(options, locals_arg, caller_dir: caller_dir, **kwargs, &block)
    end

    def self.install_on(mod)
      return unless mod.is_a?(Module)
      mod.constants(false).each do |const_name|
        child = mod.const_get(const_name, false)
        next unless child.is_a?(Module) && !child.is_a?(Class)
        child.extend(self) unless child.is_a?(self)
        install_on(child)
      end
    end
  end

  # Rails' `tag.<element>(content, **attrs) { ... }` builder for zero-arg `tag`
  # calls in CRuby helpers and `ActionView::TestCase`.
  class TagBuilder
    VOID_ELEMENTS = %w[area base br col embed hr img input link meta param source track wbr].freeze

    def method_missing(name, content = nil, **attrs, &block)
      tag_name = ActionView::ViewHelpers.content_tag_name(name.to_s)
      attr_html = attrs.empty? ? "" : ActionView::ViewHelpers.render_attrs(attrs)
      if block
        inner = block.call
        body = ActionView::ViewHelpers.html_safe_value?(inner) ? inner.to_s : ActionView::ViewHelpers.html_escape(inner.to_s)
        SafeString.new("<#{tag_name}#{attr_html}>#{body}</#{tag_name}>")
      elsif content.nil? && VOID_ELEMENTS.include?(tag_name)
        SafeString.new("<#{tag_name}#{attr_html}>")
      else
        body = content.nil? ? "" : (ActionView::ViewHelpers.html_safe_value?(content) ? content.to_s : ActionView::ViewHelpers.html_escape(content.to_s))
        SafeString.new("<#{tag_name}#{attr_html}>#{body}</#{tag_name}>")
      end
    end

    def respond_to_missing?(_name, _include_private = false)
      true
    end
  end

  # Dynamic helper fallback for `Views::*` modules on CRuby when a template
  # calls `send(helper_name, ...)` (e.g. `send(:check_box_tag, ...)` or
  # `send(:radio_button_tag, ...)`). Static calls never enter `method_missing`.
  module ViewDynamicDispatch
    def method_missing(name, *args, **kwargs, &block)
      if ActionView::ViewHelpers.respond_to?(name)
        return ActionView::ViewHelpers.public_send(name, *args, **kwargs, &block)
      end
      if defined?(ActionController::Base) && ActionController::Base.respond_to?(:helpers)
        proxy = ActionController::Base.helpers
        return proxy.public_send(name, *args, **kwargs, &block) if proxy.respond_to?(name)
      end
      super
    end

    def respond_to_missing?(name, include_private = false)
      ActionView::ViewHelpers.respond_to?(name) ||
        (defined?(ActionController::Base) && ActionController::Base.respond_to?(:helpers) && ActionController::Base.helpers.respond_to?(name)) ||
        super
    end

    def self.install_on(mod)
      return unless mod.is_a?(Module)
      mod.constants(false).each do |const_name|
        child = mod.const_get(const_name, false)
        next unless child.is_a?(Module) && !child.is_a?(Class)
        child.extend(self) unless child.is_a?(self)
        install_on(child)
      end
    end
  end
end

# Rails' `ApplicationController.helpers` / `ActionController::Base.helpers`
# class-level proxy: exposes registered `app/helpers/*` module functions,
# `ActionView::ViewHelpers`, and `RouteHelpers` for callers that hold a
# reference (`helpers = ApplicationController.helpers; helpers.foo(...)`).
module ActionController
  class HelperProxy
    def initialize(modules)
      @modules = modules
    end

    def method_missing(name, *args, **kwargs, &block)
      @modules.each do |mod|
        return mod.public_send(name, *args, **kwargs, &block) if mod.respond_to?(name)
      end
      if ActionView::ViewHelpers.respond_to?(name)
        return ActionView::ViewHelpers.public_send(name, *args, **kwargs, &block)
      end
      if defined?(RouteHelpers) && RouteHelpers.respond_to?(name)
        return RouteHelpers.public_send(name, *args, **kwargs, &block)
      end
      super
    end

    def respond_to_missing?(name, include_private = false)
      @modules.any? { |mod| mod.respond_to?(name) } ||
        ActionView::ViewHelpers.respond_to?(name) ||
        (defined?(RouteHelpers) && RouteHelpers.respond_to?(name)) ||
        super
    end
  end

  class Base
    def self.rh_helper_modules
      @rh_helper_modules ||= []
    end

    def self.register_helpers(*mods)
      list = ActionController::Base.rh_helper_modules
      mods.each { |m| list << m if m && !list.include?(m) }
      ActionController::Base.instance_variable_set(:@rh_helpers_proxy, nil)
    end

    def self.helpers
      proxy = ActionController::Base.instance_variable_get(:@rh_helpers_proxy)
      if proxy.nil?
        proxy = HelperProxy.new(ActionController::Base.rh_helper_modules)
        ActionController::Base.instance_variable_set(:@rh_helpers_proxy, proxy)
      end
      proxy
    end
  end
end

module I18n
  def self.localize(object, format: :default, locale: nil)
    ActionView::ViewHelpers.localize(object, format: format, locale: locale)
  end unless respond_to?(:localize)

  def self.l(object, format: :default, locale: nil)
    ActionView::ViewHelpers.localize(object, format: format, locale: locale)
  end unless respond_to?(:l)
end
