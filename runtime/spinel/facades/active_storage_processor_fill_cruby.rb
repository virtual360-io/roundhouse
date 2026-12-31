# frozen_string_literal: true
# CRuby / JRuby reopen of `ActiveStorage::Processor.transform_fill` over
# ruby-vips' `crop: :centre` thumbnail option. Appended to
# `runtime/active_storage_processor.rb` by `project::apply_image_processor_wiring`
# ONLY when `include_fill == true` (CRuby/JRuby); omitted on Spinel, where
# `resize_to_fill:` is refused explicitly in `src/project.rs`.
module ActiveStorage
  class Processor
    def self.transform_fill(data, variation, suffix)
      Vips::Image.thumbnail_buffer(data, variation.width, height: variation.height, crop: :centre).write_to_buffer(suffix)
    end
  end
end
