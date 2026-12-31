# frozen_string_literal: true

# What `Importmap::Map` does only where Ruby can evaluate a file and call any object: `draw(path)`, and a `resolver:` of the caller's.
module Importmap
  class Map
    def draw(path = nil, &block)
      if path && File.exist?(path.to_s)
        begin
          instance_eval(File.read(path.to_s), path.to_s)
        rescue StandardError => e
          Rails.logger.error("Unable to parse import map from #{path}: #{e.message}")
          raise InvalidFile, "Unable to parse import map from #{path}: #{e.message}"
        end
      elsif block
        block.arity.zero? ? instance_eval(&block) : block.call(self)
      end
      self
    end

    private

    # What an object of the caller's answers is its own, with no table to look it up in.
    # Asked of the helpers rather than of the resolver, which can be a mock that answers `path_to_asset` alone.
    def view_helpers?(resolver)
      ActionView::ViewHelpers.equal?(resolver) || ActionController::HelperProxy === resolver
    end

    def resolve(path, resolver)
      return nil if view_helpers?(resolver) && missing?(path)
      resolver.path_to_asset(path)
    end

    alias_method :integrity_of_asset, :integrity_of

    def integrity_of(file, resolver)
      return integrity_of_asset(file, resolver) if !@hashed || file.integrity != true || view_helpers?(resolver)
      resolver.asset_integrity(file.path) if resolver.respond_to?(:asset_integrity)
    end
  end
end
