# frozen_string_literal: true

# importmap-rails' `Importmap::Map`, for an app that builds one itself (`Importmap::Map.new.draw { pin "a" }`). Required only by such
# a tree, with the two tables it reads (runtime/importmap_tables.rb): `Importmap::FILES`, the app's JavaScript by its path in the
# source, and `Importmap::HASHES`, each asset's integrity by its logical path, `""` for none. Not looked up on disk: the emitted app
# carries no source tree. A `resolver:` other than the view helpers, and `draw(file)`, are CRuby's (importmap_map_cruby.rb).
module Importmap
  class MappedDir
    attr_reader :dir, :path, :under, :preload, :integrity

    def initialize(dir, path, under, preload, integrity)
      @dir = dir
      @path = path
      @under = under
      @preload = preload
      @integrity = integrity
    end
  end

  class MappedFile
    attr_reader :name, :path, :preload, :integrity

    def initialize(name, path, preload, integrity)
      @name = name
      @path = path
      @preload = preload
      @integrity = integrity
    end

    def to_s
      "#{@name} #{@path} #{@preload.inspect} #{@integrity.inspect}"
    end

    def inspect
      "#<Importmap::MappedFile #{self}>"
    end
  end

  class Map
    class InvalidFile < StandardError
    end

    attr_reader :packages, :directories

    def initialize
      @hashed = false
      @packages = {}
      @directories = {}
      @json_cache = {}
      @package_cache = {}
    end

    # Yields the map rather than evaluating the block on it: `lower::importmap_map` gives the block's bare calls this receiver.
    def draw
      yield self
      self
    end

    def enable_integrity!
      clear_cache
      @hashed = true
    end

    def pin(name, to: nil, preload: true, integrity: true)
      clear_cache
      @packages[name] = MappedFile.new(name, to.nil? ? "#{name}.js" : to, preload, integrity)
    end

    def pin_all_from(dir, under: nil, to: nil, preload: true, integrity: true)
      clear_cache
      @directories[dir.to_s] = MappedDir.new(dir.to_s, to, under, preload, integrity)
    end

    def preloaded_module_paths(resolver:, entry_point: "application", cache_key: "preloaded_module_paths")
      preloaded_module_packages(resolver: resolver, entry_point: entry_point, cache_key: cache_key).keys
    end

    def preloaded_module_packages(resolver:, entry_point: "application", cache_key: "preloaded_module_packages")
      held = @package_cache[cache_key.to_s]
      return held unless held.nil?
      entries = entry_point.is_a?(Array) ? entry_point : [entry_point]
      found = {}
      expanded_packages.each do |_name, file|
        next unless preloaded?(file.preload, entries)
        path = resolve(file.path, resolver)
        next if path.nil?
        found[path] = MappedFile.new(file.name, file.path, file.preload, integrity_of(file, resolver))
      end
      @package_cache[cache_key.to_s] = found
      found
    end

    def to_json(resolver:, cache_key: "json")
      held = @json_cache[cache_key.to_s]
      return held unless held.nil?
      imports = {}
      integrity = {}
      expanded_packages.each do |name, file|
        path = resolve(file.path, resolver)
        next if path.nil?
        imports[name] = path
        hash = integrity_of(file, resolver)
        integrity[path] = hash unless hash.nil?
      end
      map = { "imports" => imports }
      map["integrity"] = integrity unless integrity.empty?
      json = JSON.pretty_generate(map)
      @json_cache[cache_key.to_s] = json
      json
    end

    def digest(resolver:)
      Digest::SHA1.hexdigest(to_json(resolver: resolver))
    end

    private

    def clear_cache
      @json_cache = {}
      @package_cache = {}
    end

    def preloaded?(preload, entries)
      return true if preload == true
      return false if preload == false || preload.nil?
      names = preload.is_a?(Array) ? preload : [preload]
      names.any? { |name| entries.include?(name) }
    end

    def resolve(path, _resolver)
      missing?(path) ? nil : ActionView::ViewHelpers.asset_path(path)
    end

    # A name no asset has: `asset_path` answers a path for it, where Propshaft raises and the gem skips the pin. A gem's own asset
    # (`turbo.min.js`) is in no table, only beside the app's.
    def missing?(path)
      return false if path.start_with?("/") || ActionView::ViewHelpers.asset_url?(path)
      logical = path.split(/[?#]/).first.to_s
      !HASHES.key?(logical) && !File.exist?("static/assets/#{logical}")
    end

    def integrity_of(file, _resolver)
      return nil unless @hashed
      if file.integrity == true
        hash = HASHES.fetch(file.path, "")
        return hash.empty? ? nil : hash
      end
      file.integrity.is_a?(String) ? file.integrity.to_s : nil
    end

    def expanded_packages
      expanded = @packages.dup
      @directories.each do |_dir, mapping|
        # `Rails.root.join("app/javascript")` names the same folder.
        root = mapping.dir.delete_prefix("#{Rails.root}/").delete_prefix("./").chomp("/") + "/"
        FILES.each do |file|
          next unless file.start_with?(root)
          rel = file[root.length, file.length - root.length].to_s
          stem = rel.sub(/\.jsm?\z/, "")
          stem = stem == "index" ? "" : stem.delete_suffix("/index")
          names = []
          names << mapping.under.to_s unless mapping.under.nil?
          names << stem unless stem.empty?
          into = mapping.path.nil? ? mapping.under : mapping.path
          path = into.nil? || into.empty? ? rel : "#{into}/#{rel}"
          name = names.join("/")
          expanded[name] = MappedFile.new(name, path, mapping.preload, mapping.integrity)
        end
      end
      expanded
    end
  end
end
