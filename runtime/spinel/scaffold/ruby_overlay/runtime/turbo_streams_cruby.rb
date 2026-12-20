# frozen_string_literal: true
# CRuby-only Turbo::StreamsChannel extensions: multi-streamable `*streamables`
# + `partial:`/`locals:`/`targets:`/`content:` and `_later_to` variants used by
# `Turbo::Broadcastable` instance methods (`broadcast_replace_later_to`, etc.).
module Turbo
  class StreamsChannel
    class << self
      def _cruby_stream_name(streamables)
        if streamables.length == 1 && streamables[0].is_a?(String)
          return streamables[0]
        end
        parts = streamables.flatten.reject do |s|
          s.nil? || s == false || (s.is_a?(String) && s.strip.empty?)
        end
        return nil if parts.empty?
        Turbo::Streams::StreamName.stream_name_from(parts)
      end

      def _cruby_render_body(html, content, rendering)
        return html.to_s unless html.nil?
        return content.to_s unless content.nil?
        if rendering && !rendering.empty? && defined?(ActionView::ViewHelpers) && ActionView::ViewHelpers.respond_to?(:render_view_dynamic)
          # Broadcasts render out-of-band (like Rails' ApplicationController.render),
          # never inheriting instance variables from whatever controller last ran.
          prev_ctrl = defined?(ActionController::Current) ? ActionController::Current.controller : nil
          ActionController::Current.controller = nil if defined?(ActionController::Current)
          begin
            return ActionView::ViewHelpers.render_view_dynamic(**rendering).to_s
          ensure
            ActionController::Current.controller = prev_ctrl if defined?(ActionController::Current)
          end
        end
        ""
      end

      def broadcast_replace_to(*streamables, target: nil, targets: nil, html: nil, content: nil, attributes: "", **rendering)
        if REPLACE_EXPECTED[0] >= 0
          REPLACE_CALLS[0] = REPLACE_CALLS[0] + 1
          return nil
        end
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        body = _cruby_render_body(html, content, rendering)
        if target.nil? && !targets.nil?
          extra = %( targets="#{ActionView::ViewHelpers.html_escape(targets.to_s)}")
          Broadcasts.record(action: :replace, stream: stream, target: "", html: body, attributes: "#{attributes}#{extra}")
        else
          Broadcasts.record(action: :replace, stream: stream, target: target.to_s, html: body, attributes: attributes)
        end
      end

      def broadcast_replace_later_to(*streamables, **rendering)
        broadcast_replace_to(*streamables, **rendering)
      end

      def broadcast_update_to(*streamables, target: nil, targets: nil, html: nil, content: nil, attributes: "", **rendering)
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        body = _cruby_render_body(html, content, rendering)
        if target.nil? && !targets.nil?
          extra = %( targets="#{ActionView::ViewHelpers.html_escape(targets.to_s)}")
          Broadcasts.record(action: :update, stream: stream, target: "", html: body, attributes: "#{attributes}#{extra}")
        else
          Broadcasts.record(action: :update, stream: stream, target: target.to_s, html: body, attributes: attributes)
        end
      end

      def broadcast_update_later_to(*streamables, **rendering)
        broadcast_update_to(*streamables, **rendering)
      end

      def broadcast_append_to(*streamables, target: nil, targets: nil, html: nil, content: nil, attributes: "", **rendering)
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        body = _cruby_render_body(html, content, rendering)
        if target.nil? && !targets.nil?
          extra = %( targets="#{ActionView::ViewHelpers.html_escape(targets.to_s)}")
          Broadcasts.record(action: :append, stream: stream, target: "", html: body, attributes: "#{attributes}#{extra}")
        else
          Broadcasts.record(action: :append, stream: stream, target: target.to_s, html: body, attributes: attributes)
        end
      end

      def broadcast_append_later_to(*streamables, **rendering)
        broadcast_append_to(*streamables, **rendering)
      end

      def broadcast_prepend_to(*streamables, target: nil, targets: nil, html: nil, content: nil, attributes: "", **rendering)
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        body = _cruby_render_body(html, content, rendering)
        if target.nil? && !targets.nil?
          extra = %( targets="#{ActionView::ViewHelpers.html_escape(targets.to_s)}")
          Broadcasts.record(action: :prepend, stream: stream, target: "", html: body, attributes: "#{attributes}#{extra}")
        else
          Broadcasts.record(action: :prepend, stream: stream, target: target.to_s, html: body, attributes: attributes)
        end
      end

      def broadcast_prepend_later_to(*streamables, **rendering)
        broadcast_prepend_to(*streamables, **rendering)
      end

      def broadcast_remove_to(*streamables, target: nil, targets: nil, attributes: "", **_rendering)
        if REMOVE_EXPECTED[0] >= 0
          REMOVE_CALLS[0] = REMOVE_CALLS[0] + 1
          return nil
        end
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        if target.nil? && !targets.nil?
          extra = %( targets="#{ActionView::ViewHelpers.html_escape(targets.to_s)}")
          Broadcasts.record(action: :remove, stream: stream, target: "", html: "", attributes: "#{attributes}#{extra}")
        else
          Broadcasts.record(action: :remove, stream: stream, target: target.to_s, html: "", attributes: attributes)
        end
      end

      def broadcast_before_to(*streamables, target: nil, targets: nil, html: nil, content: nil, attributes: "", **_rendering)
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        body = (html || content || "").to_s
        if target.nil? && !targets.nil?
          extra = %( targets="#{ActionView::ViewHelpers.html_escape(targets.to_s)}")
          Broadcasts.record(action: :before, stream: stream, target: "", html: body, attributes: "#{attributes}#{extra}")
        else
          Broadcasts.record(action: :before, stream: stream, target: target.to_s, html: body, attributes: attributes)
        end
      end

      def broadcast_after_to(*streamables, target: nil, targets: nil, html: nil, content: nil, attributes: "", **_rendering)
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        body = (html || content || "").to_s
        if target.nil? && !targets.nil?
          extra = %( targets="#{ActionView::ViewHelpers.html_escape(targets.to_s)}")
          Broadcasts.record(action: :after, stream: stream, target: "", html: body, attributes: "#{attributes}#{extra}")
        else
          Broadcasts.record(action: :after, stream: stream, target: target.to_s, html: body, attributes: attributes)
        end
      end

      def broadcast_action_to(*streamables, action:, target: nil, targets: nil, html: nil, content: nil, attributes: "", **_rendering)
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        body = (html || content || "").to_s
        if target.nil? && !targets.nil?
          extra = %( targets="#{ActionView::ViewHelpers.html_escape(targets.to_s)}")
          Broadcasts.record(action: action.to_sym, stream: stream, target: "", html: body, attributes: "#{attributes}#{extra}")
        else
          Broadcasts.record(action: action.to_sym, stream: stream, target: target.to_s, html: body, attributes: attributes)
        end
      end

      def broadcast_action_later_to(*streamables, action:, **rendering)
        broadcast_action_to(*streamables, action: action, **rendering)
      end

      def broadcast_render_to(*streamables, html: nil, content: nil, **_rendering)
        stream = _cruby_stream_name(streamables)
        return nil if stream.nil?
        body = (html || content || "").to_s
        Broadcasts.log_append({ action: :render, stream: stream, target: "", html: body, attributes: "" })
        Broadcasts::TRANSPORTS[0].broadcast(stream, body)
        nil
      end

      def broadcast_render_later_to(*streamables, **rendering)
        broadcast_render_to(*streamables, **rendering)
      end
    end
  end
end
