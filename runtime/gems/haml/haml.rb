# frozen_string_literal: true
# `Haml::AttributeBuilder` and `Haml::ObjectRef` of haml 7.5.2, over the values the shared `haml_attrs` can't take apart.
module ActionView
  module ViewHelpers
    def self.haml_attrs(attrs)
      return "" if attrs.empty?
      names = attrs.keys.map(&:to_s)
      return haml_attrs(haml_merged(attrs)) if names.uniq.size < names.size
      out = +""
      attrs.sort_by { |k, _| k.to_s }.each do |k, v|
        name = k.to_s
        if name == "class"
          out << " class=\"" << attr_escape(haml_class_text(v)) << "\""
        elsif name == "id"
          out << " id=\"" << attr_escape(haml_list(v).join("_")) << "\""
        elsif v.is_a?(Hash) && (name == "data" || name == "aria")
          nested = haml_nested(name, v)
          nested.keys.sort.each { |inner| out << haml_attr(inner, nested[inner]) }
        else
          out << haml_attr(name, v)
        end
      end
      out
    end

    # `first`'s class and id with `rest`'s after them, and `rest`'s own value of any other name.
    def self.haml_merge(first, rest)
      merged = {}
      first.each { |k, v| merged[k.to_s] = v }
      rest.each do |k, v|
        name = k.to_s
        if name == "class" && merged.key?(name)
          merged[name] = haml_class(haml_class_text(merged[name]), v)
        elsif name == "id" && merged.key?(name)
          merged[name] = haml_id(haml_list(merged[name]).join("_"), v)
        elsif (name == "data" || name == "aria") && v.is_a?(Hash) && merged[name].is_a?(Hash)
          merged[name] = haml_nested_merge(merged[name], v)
        else
          merged[name] = v
        end
      end
      merged
    end

    # No name a page can give: it is taken out before the names are written.
    HAML_MERGED = "\0merged"

    # Haml keeps these four as lists inside `data:` too, so an id there is written `[1, 2]`, and one alone `[1]`.
    def self.haml_nested_merge(first, rest)
      # A third Hash adds to the lists the first two left, not a list around them.
      given = first.key?(HAML_MERGED) ? [rest] : [first, rest]
      merged = first.key?(HAML_MERGED) ? first.dup : { HAML_MERGED => true }
      given.each do |attrs|
        attrs.each do |k, v|
          name = k.to_s
          kept = name == "id" || name == "class" || name == "data" || name == "aria"
          merged[name] = kept ? (merged[name] || []) + [v] : v
        end
      end
      merged
    end

    # `%li[loan, :late]`.
    def self.haml_object(object, prefix = nil)
      return {} unless object
      name = object.respond_to?(:haml_object_ref) ? object.haml_object_ref.to_s : haml_underscore(object.class.to_s)
      name = "#{prefix}_#{name}" if prefix
      { "class" => name, "id" => "#{name}_#{object.id || "new"}" }
    end

    def self.haml_underscore(name)
      name.gsub("::", "_").gsub(/([A-Z]+)([A-Z][a-z])/, '\1_\2').gsub(/([a-z\d])([A-Z])/, '\1_\2').downcase
    end

    # `{ id: 1, "id" => 2 }`, one name to haml.
    def self.haml_merged(attrs)
      attrs.reduce({}) { |merged, (k, v)| haml_merge(merged, { k => v }) }
    end

    def self.haml_class(static_classes, value)
      return static_classes unless value
      tokens = static_classes.split(" ")
      given = value.is_a?(Array) ? haml_list(value) : value.to_s.split(" ")
      (tokens + given).uniq.join(" ")
    end

    def self.haml_id(static_id, value)
      given = haml_list(value)
      static_id == "" ? given.join("_") : [static_id, *given].join("_")
    end

    def self.haml_class_text(value)
      value.is_a?(Array) ? haml_list(value).uniq.join(" ") : (value || "").to_s
    end

    # The values that hold, a list's lists among them.
    def self.haml_list(value)
      return value ? [value.to_s] : [] unless value.is_a?(Array)
      value.flat_map { |v| haml_list(v) }
    end

    def self.haml_nested(name, attrs)
      out = {}
      attrs.each do |k, v|
        next if v.equal?(attrs) || k == HAML_MERGED
        inner = k.nil? ? name : "#{name}-#{k.to_s.tr("_", "-")}"
        if v.is_a?(Hash)
          out.merge!(haml_nested(inner, v))
        elsif v
          out[inner] = v
        end
      end
      out
    end
  end
end
