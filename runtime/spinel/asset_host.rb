# frozen_string_literal: true

# `config.asset_host` (`config.action_controller.asset_host`): the host every asset path is written on, as actionview 8.1's
# `compute_asset_host`. Required only by an app that names it, after the view helpers, whose bodies that answer a path these replace.
module ActionController
  class Base
    # Read once, as Rails settles it when it boots.
    def self.asset_host
      self.asset_host = Rails.application.asset_host_setting unless @asset_host_given
      @asset_host
    end

    def self.asset_host=(host)
      @asset_host_given = true
      @asset_host = host
    end
  end
end

module ActionView
  module ViewHelpers
    # A path of this app on the host; a URL, and a path where no host is set, as given.
    def self.on_asset_host(path)
      host = ActionController::Base.asset_host
      return path if !host || path.empty? || asset_url?(path)
      # A `?…` or `#…` of at least one character after the mark is no part of what picks a `%d` host.
      cut = path.length
      query = path.index("?")
      cut = query if !query.nil? && query < cut && query < path.length - 1
      fragment = path.index("#")
      cut = fragment if !fragment.nil? && fragment < cut && fragment < path.length - 1
      bare = path[0, cut].to_s
      name = host.to_s
      name = name.sub("%d", (Zlib.crc32(bare) % 4).to_s) if name.include?("%d")
      unless asset_url?(name)
        request = ActionController::Current.request
        name = request.nil? ? "//#{name}" : "#{request.protocol}#{name}"
      end
      # As `File.join`, which an empty host leaves with `http:/a.png`.
      "#{name.sub(%r{/+\z}, "")}/#{bare.sub(%r{\A/+}, "")}#{path[cut, path.length - cut]}"
    end

    # `skip_pipeline:` names a file of the kind's own folder in public/.
    def self.hosted_asset(source, folder, skip_pipeline)
      return source if source.empty? || asset_url?(source)
      return on_asset_host(source) if source.start_with?("/")
      on_asset_host(skip_pipeline ? "#{folder}/#{source}" : digested_asset_path(source))
    end

    def self.asset_path(source, skip_pipeline: false)
      hosted_asset(source, "", skip_pipeline)
    end

    def self.image_path(source, skip_pipeline: false)
      hosted_asset(source, "/images", skip_pipeline)
    end

    def self.path_to_javascript(source, skip_pipeline: false)
      relative = !source.start_with?("/") && !asset_url?(source)
      asset_href(skip_pipeline && relative ? "/javascripts/#{source}" : source, ".js")
    end

    def self.javascript_path(source, skip_pipeline: false)
      path_to_javascript(source, skip_pipeline: skip_pipeline)
    end

    def self.asset_url(source, skip_pipeline: false)
      asset_origin(source, hosted_asset(source, "", skip_pipeline))
    end

    def self.image_url(source, skip_pipeline: false)
      asset_origin(source, hosted_asset(source, "/images", skip_pipeline))
    end

    # Not by the path's look: an empty host answers `http:/a.png`.
    def self.asset_origin(source, path)
      return path if source.empty? || asset_url?(source) || ActionController::Base.asset_host
      request_asset_url(path)
    end

    class << self
      alias_method :asset_href_of_app, :asset_href
      alias_method :importmap_tags_of_app, :javascript_importmap_tags
      alias_method :importmap_json_tag_of_app, :importmap_json_tag
      alias_method :importmap_link_tags_of_app, :importmap_link_tags
    end

    def self.asset_href(source, ext)
      on_asset_host(asset_href_of_app(source, ext))
    end

    # The import map's paths are the app's own, written at compile time: in its pins, its JSON and its links.
    def self.javascript_importmap_tags(pins, entry = "application")
      importmap_tags_of_app(pins.map { |pin| { name: pin[:name], path: on_asset_host(pin[:path]) } }, entry)
    end

    def self.importmap_json_tag(json)
      # A path is the value of an import, whose name can start with a slash too, and the name of an integrity.
      cut = json.index("\n  \"integrity\": {") || json.length
      imports = json[0, cut].to_s.gsub(%r{": "/[^"]*"}) { |pair| "\": \"#{on_asset_host(pair[4, pair.length - 5].to_s)}\"" }
      integrity = json[cut, json.length - cut].to_s.gsub(%r{"/[^"]*":}) { |name| "\"#{on_asset_host(name[1, name.length - 3].to_s)}\":" }
      importmap_json_tag_of_app(imports + integrity)
    end

    def self.importmap_link_tags(links)
      hosted = links.map do |link|
        cut = link.index("\"").to_i
        "#{on_asset_host(link[0, cut].to_s)}#{link[cut, link.length - cut]}"
      end
      importmap_link_tags_of_app(hosted)
    end
  end
end
