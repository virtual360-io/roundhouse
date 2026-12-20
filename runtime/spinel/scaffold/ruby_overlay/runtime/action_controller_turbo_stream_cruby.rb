# frozen_string_literal: true
# CRuby `ActionController::Base#turbo_stream` (`Turbo::Streams::TagBuilder`)
# and dynamic `render(turbo_stream: ...)` / `render(partial: ...)` support.
module Turbo
  module Streams
    class TagBuilder
      def initialize(controller = nil)
        @controller = controller
      end

      %i[append prepend replace update before after].each do |action_name|
        define_method(action_name) do |target, content = nil, partial: nil, locals: {}, html: nil, **kwargs, &block|
          body = render_stream_body(content, partial: partial, locals: locals, html: html, extra: kwargs, &block)
          build_tag(action_name, target: resolve_target(target), content: body)
        end

        define_method(:"#{action_name}_all") do |targets, content = nil, partial: nil, locals: {}, html: nil, **kwargs, &block|
          body = render_stream_body(content, partial: partial, locals: locals, html: html, extra: kwargs, &block)
          build_tag(action_name, targets: targets.to_s, content: body)
        end
      end

      def remove(target)
        build_tag(:remove, target: resolve_target(target), content: nil)
      end

      def remove_all(targets)
        build_tag(:remove, targets: targets.to_s, content: nil)
      end

      def refresh(request_id: nil, **attrs)
        attr_str = +""
        attr_str << " request-id=\"#{ActionView::ViewHelpers.escape_attr_value(request_id.to_s)}\"" unless request_id.nil?
        attrs.each do |k, v|
          next if v.nil?
          name = ActionView::ViewHelpers.attribute_name(k)
          next if name.empty?
          attr_str << " #{name}=\"#{ActionView::ViewHelpers.escape_attr_value(v.to_s)}\""
        end
        SafeString.new("<turbo-stream action=\"refresh\"#{attr_str}></turbo-stream>")
      end

      private

      def resolve_target(target)
        if target.is_a?(String) || target.is_a?(Symbol)
          target.to_s
        elsif defined?(ActionView::RecordIdentifier)
          ActionView::RecordIdentifier.dom_id(target)
        else
          target.to_s
        end
      end

      def render_stream_body(content, partial:, locals:, html:, extra:, &block)
        if !html.nil?
          html.to_s
        elsif !partial.nil?
          merged = locals.is_a?(Hash) ? locals.dup : {}
          extra.each { |k, v| merged[k] = v unless %i[formats variants].include?(k) }
          ActionView::ViewHelpers.render_view_dynamic(partial: partial, locals: merged, controller: @controller).to_s
        elsif !content.nil?
          content.to_s
        elsif block
          block.call.to_s
        else
          ""
        end
      end

      def build_tag(action_name, target: nil, targets: nil, content: nil)
        attr = if targets
          "targets=\"#{ActionView::ViewHelpers.escape_attr_value(targets)}\""
        else
          "target=\"#{ActionView::ViewHelpers.escape_attr_value(target.to_s)}\""
        end
        if content.nil?
          SafeString.new("<turbo-stream action=\"#{action_name}\" #{attr}></turbo-stream>")
        else
          SafeString.new("<turbo-stream action=\"#{action_name}\" #{attr}><template>#{content}</template></turbo-stream>")
        end
      end
    end
  end
end

module ActionController
  class Base
    RH_RENDER_NO_BODY = Object.new.freeze

    def turbo_stream
      Turbo::Streams::TagBuilder.new(self)
    end

    alias_method :rh_base_render, :render

    def render(body = RH_RENDER_NO_BODY, status: :ok, content_type: nil, location: nil,
               turbo_stream: nil, partial: nil, locals: nil, inline: nil, plain: nil, html: nil, **extra)
      if !turbo_stream.nil?
        rendered = turbo_stream.is_a?(Array) ? turbo_stream.map(&:to_s).join("\n") : turbo_stream.to_s
        return rh_base_render(rendered, status: status, content_type: content_type || "text/vnd.turbo-stream.html", location: location)
      end
      if body.equal?(RH_RENDER_NO_BODY)
        if !partial.nil?
          rendered = ActionView::ViewHelpers.render_view_dynamic(partial: partial, locals: locals || {}, controller: self, **extra).to_s
          return rh_base_render(rendered, status: status, content_type: content_type, location: location)
        elsif !inline.nil?
          rendered = ActionView::ViewHelpers.render_view_dynamic(inline: inline, locals: locals || {}, controller: self).to_s
          return rh_base_render(rendered, status: status, content_type: content_type, location: location)
        elsif !plain.nil?
          return rh_base_render(plain.to_s, status: status, content_type: content_type || "text/plain", location: location)
        elsif !html.nil?
          return rh_base_render(html.to_s, status: status, content_type: content_type || "text/html", location: location)
        else
          # Preserve baseline ArgumentError when an unmodeled `render(...)` option
          # (e.g. `render(layout: "other")`) reaches the runtime without a body.
          return rh_base_render(status: status, content_type: content_type, location: location)
        end
      end
      rh_base_render(body, status: status, content_type: content_type, location: location)
    end
  end
end
