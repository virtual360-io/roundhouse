//! PR #5 end-to-end tests: ActiveStorage variant options (`resize_to_fill:`,
//! `saver:`, `preprocessed:`, constant dimensions), signed variation URLs &
//! security in `Representations::RedirectController#show`, `Attached#attachment`,
//! `Model.reflect_on_attachment` / `reflect_on_all_attachments`, and
//! `ActiveStorage::TransformJob` lifecycle.

use super::emit_and_run;

fn schema() -> &'static str {
    r#"ActiveRecord::Schema.define do
  create_table "channels", force: :cascade do |t|
    t.string "name"
    t.string "type"
  end
  create_table "featured_channels", force: :cascade do |t|
    t.string "name"
  end
  create_table "active_storage_blobs", force: :cascade do |t|
    t.string "key", null: false
    t.string "filename", null: false
    t.string "content_type"
    t.text "metadata"
    t.string "service_name", null: false
    t.bigint "byte_size", null: false
    t.string "checksum"
    t.datetime "created_at", null: false
  end
  create_table "active_storage_attachments", force: :cascade do |t|
    t.string "name", null: false
    t.string "record_type", null: false
    t.bigint "record_id", null: false
    t.bigint "blob_id", null: false
    t.datetime "created_at", null: false
  end
  create_table "active_storage_variant_records", force: :cascade do |t|
    t.integer "blob_id", null: false
    t.string "variation_digest", null: false
  end
end
"#
}

fn app() -> emit_and_run::Overlay {
    emit_and_run::empty_app()
        .write(
            "app/models/application_record.rb",
            "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n",
        )
        .write(
            "app/controllers/application_controller.rb",
            "class ApplicationController < ActionController::Base\nend\n",
        )
        .write("db/schema.rb", schema())
        .write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
        .write(
            "app/models/concerns/has_thumbnail.rb",
            r#"module HasThumbnail
  extend ActiveSupport::Concern

  PLAYER_SIZE = [1280, 720].freeze
  CARD_SIZE = [100, 100].freeze

  included do
    has_one_attached :thumbnail do |attachable|
      attachable.variant :player, resize_to_fill: PLAYER_SIZE, format: :webp, saver: { strip: true, quality: 80 }, preprocessed: true
      attachable.variant :card, resize_to_fill: CARD_SIZE, format: :webp, saver: { strip: true, quality: 80 }
      attachable.variant :card_q82, resize_to_fill: CARD_SIZE, format: :webp, saver: { strip: true, quality: 82 }
      attachable.variant :limit_keep, resize_to_limit: [100, 100]
      attachable.variant :limit_webp, resize_to_limit: [100, 100], format: :webp
      attachable.variant :limit_pre_false, resize_to_limit: [100, 100], format: :webp, preprocessed: false
      attachable.variant :limit_strip_false, resize_to_limit: [100, 100], format: :webp, saver: { strip: false }
      attachable.variant :fit_webp, resize_to_fit: [100, 100], format: :webp
      attachable.variant :png_stripped, resize_to_limit: [100, 100], format: :png, saver: { strip: true, quality: 80 }
      attachable.variant :gif_stripped, resize_to_limit: [100, 100], format: :gif, saver: { strip: true, quality: 80 }
      attachable.variant :no_resize_strip, saver: { strip: true }
      attachable.variant :dup_v, resize_to_limit: [20, 20]
      attachable.variant :dup_v, resize_to_limit: [60, 60], format: :webp
    end
  end
end
"#,
        )
        .write(
            "app/models/channel.rb",
            r#"class Channel < ApplicationRecord
  # Shadows HasThumbnail::PLAYER_SIZE — concern's own constant MUST win inside included do.
  PLAYER_SIZE = [10, 10].freeze

  include HasThumbnail

  has_one_attached :cover do |attachable|
    attachable.variant :small, resize_to_fill: PLAYER_SIZE, format: :webp
  end

  has_many_attached :gallery

  def self.reflect_variant_width(image, variant_name)
    attachment = image.attachment
    return nil unless attachment
    reflection = attachment.record.class.reflect_on_attachment(attachment.name)
    definition = reflection.named_variants[variant_name]
    return nil unless definition
    definition.transformations.fetch(:resize_to_fill).first
  end

  def self.variant_url_via_attachment(image, variant_name)
    attachment = image.attachment
    return nil unless attachment
    attachment.variant(variant_name).processed.url
  end

  def self.variant_url_via_transformations(image, variant_name)
    attachment = image.attachment
    return nil unless attachment
    definition = attachment.record.class.reflect_on_attachment(attachment.name).named_variants[variant_name]
    return nil unless definition
    attachment.variant(definition.transformations).processed.url
  end
end
"#,
        )
        .write(
            "app/models/base_channel.rb",
            r#"class BaseChannel < ApplicationRecord
  self.abstract_class = true
  include HasThumbnail

  has_one_attached :cover do |attachable|
    attachable.variant :small, resize_to_limit: [40, 40], format: :webp
  end

  has_many_attached :gallery
end
"#,
        )
        .write(
            "app/models/featured_channel.rb",
            r#"class FeaturedChannel < BaseChannel
  has_one_attached :cover do |attachable|
    attachable.variant :hero, resize_to_fill: [300, 200], format: :webp
  end

  has_one_attached :badge
end
"#,
        )
        .write(
            "app/models/sub_channel.rb",
            "class SubChannel < Channel\nend\n",
        )
}

#[test]
fn variants_concern_precedence_vips_and_redirect_security() {
    app()
        .run_ruby(
            r##"
require "rack/mock"
require "uri"
require "vips"
require_relative "app/models/channel"

# 1. Concern lexical precedence: HasThumbnail::PLAYER_SIZE ([1280, 720]) wins
#    over Channel::PLAYER_SIZE ([10, 10]) on :thumbnail, while Channel's own
#    :cover uses [10, 10].
thumb_refl = Channel.reflect_on_attachment(:thumbnail)
raise "missing thumbnail reflection" if thumb_refl.nil?
player_dims = thumb_refl.named_variants[:player].transformations.fetch(:resize_to_fill)
raise "concern PLAYER_SIZE shadowed: #{player_dims.inspect}" unless player_dims == [1280, 720]
cover_dims = Channel.reflect_on_attachment(:cover).named_variants[:small].transformations.fetch(:resize_to_fill)
raise "model PLAYER_SIZE wrong: #{cover_dims.inspect}" unless cover_dims == [10, 10]

# 2. Live libvips transforms:
#    - 400x200 -> :card (fill 100x100 webp Q=80 strip) => exact 100x100 WebP
#    - 50x50   -> :card (fill 100x100 webp Q=80 strip) => exact 100x100 WebP
#    - PNG/GIF with saver: { strip: true, quality: 80 } => succeeds (Q= skipped)
#    - no-resize with saver: { strip: true } => preserves 400x200
png400 = Vips::Image.black(400, 200, bands: 3).cast(:uchar).write_to_buffer(".png")
png50 = Vips::Image.black(50, 50, bands: 3).cast(:uchar).write_to_buffer(".png")

ActiveJob.enqueue_without_running
ch = Channel.create!(name: "Vips")
ch.thumbnail.attach(png400, "wide.png", "image/png")

card_var = ch.thumbnail.variant(:card).processed
card_bytes = card_var.image_blob.download
card_img = Vips::Image.new_from_buffer(card_bytes, "")
raise "400x200 fill got #{card_img.width}x#{card_img.height}" unless card_img.width == 100 && card_img.height == 100
raise "expected image/webp got #{card_var.image_blob.content_type}" unless card_var.image_blob.content_type == "image/webp"

ch_small = Channel.create!(name: "Small")
ch_small.thumbnail.attach(png50, "small.png", "image/png")
small_card = ch_small.thumbnail.variant(:card).processed
small_img = Vips::Image.new_from_buffer(small_card.image_blob.download, "")
raise "50x50 fill got #{small_img.width}x#{small_img.height}" unless small_img.width == 100 && small_img.height == 100

png_v = ch.thumbnail.variant(:png_stripped).processed
png_img = Vips::Image.new_from_buffer(png_v.image_blob.download, "")
raise "png_stripped got #{png_img.width}x#{png_img.height}" unless png_img.width == 100 && png_img.height == 50

gif_v = ch.thumbnail.variant(:gif_stripped).processed
gif_img = Vips::Image.new_from_buffer(gif_v.image_blob.download, "")
raise "gif_stripped got #{gif_img.width}x#{gif_img.height}" unless gif_img.width == 100 && gif_img.height == 50

no_resize_v = ch.thumbnail.variant(:no_resize_strip).processed
nr_img = Vips::Image.new_from_buffer(no_resize_v.image_blob.download, "")
raise "no_resize_strip got #{nr_img.width}x#{nr_img.height}" unless nr_img.width == 400 && nr_img.height == 200

# 3. Digest semantics:
#    - distinct for limit vs fill and quality 80 vs 82
#    - identical for preprocessed true/false/omitted and strip: false vs omitted
v_limit = ch.thumbnail.find_variation(:limit_webp)
v_fill = ch.thumbnail.find_variation(:card)
v_q82 = ch.thumbnail.find_variation(:card_q82)
v_pre_false = ch.thumbnail.find_variation(:limit_pre_false)
v_strip_false = ch.thumbnail.find_variation(:limit_strip_false)
v_fit = ch.thumbnail.find_variation(:fit_webp)
raise "limit vs fill digest collided" if v_limit.digest == v_fill.digest
raise "q80 vs q82 digest collided" if v_fill.digest == v_q82.digest
raise "preprocessed affected digest" unless v_limit.digest == v_pre_false.digest
raise "strip: false affected digest" unless v_limit.digest == v_strip_false.digest
raise "fit digest not backwards-compatible: #{v_fit.digest}" unless v_fit.digest == "limit-100x100-webp"
raise "limit_keep digest wrong: #{ch.thumbnail.find_variation(:limit_keep).digest}" unless ch.thumbnail.find_variation(:limit_keep).digest == "limit-100x100-keep"

# 4. Security & backwards-compat through Representations::RedirectController#show:
get = ->(path) { Main.run_app(Rack::MockRequest.env_for("http://local.test#{path}")) }
follow = ->(path) do
  status, headers, _ = get.call(path)
  raise "expected 302 for #{path}, got #{status}" unless status == 302
  loc = URI.parse(headers.fetch("location")).request_uri
  s2, _, b2 = get.call(loc)
  raise "expected 200 for #{loc}, got #{s2}" unless s2 == 200
  b2.to_a.join
end

ch_sec = Channel.create!(name: "Security")
ch_sec.thumbnail.attach(png400, "sec.png", "image/png")
blob = ch_sec.thumbnail.blob
sid = blob.signed_id

# 4a. Signed URL round-trip for format: :webp variant processes and serves transformed WebP (NOT original 400x200).
before_count = ActiveStorage::VariantRecord.count
webp_url = ch_sec.thumbnail.variant(:card).url
bytes_webp = follow.call(webp_url)
img_webp = Vips::Image.new_from_buffer(bytes_webp, "")
raise "signed webp url served #{img_webp.width}x#{img_webp.height}" unless img_webp.width == 100 && img_webp.height == 100
raise "signed webp did not create variant record" unless ActiveStorage::VariantRecord.count == before_count + 1

# 4b. Signed URL round-trip for format-less variant (format: "", wire token "keep" — P1!):
before_count = ActiveStorage::VariantRecord.count
keep_url = ch_sec.thumbnail.variant(:limit_keep).url
bytes_keep = follow.call(keep_url)
img_keep = Vips::Image.new_from_buffer(bytes_keep, "")
raise "signed keep url served #{img_keep.width}x#{img_keep.height}" unless img_keep.width == 100 && img_keep.height == 50
raise "signed keep did not create variant record" unless ActiveStorage::VariantRecord.count == before_count + 1

# 4c. Pre-existing legacy `limit-100x100-keep` and `limit-100x100-webp` rows ARE served from existing variant blobs!
ch_sec.thumbnail.variant(:limit_webp).processed
before_count = ActiveStorage::VariantRecord.count
legacy_keep_bytes = follow.call("/rails/active_storage/representations/redirect/#{sid}/limit-100x100-keep/sec.png")
lk_img = Vips::Image.new_from_buffer(legacy_keep_bytes, "")
raise "legacy keep served #{lk_img.width}x#{lk_img.height}" unless lk_img.width == 100 && lk_img.height == 50
legacy_webp_bytes = follow.call("/rails/active_storage/representations/redirect/#{sid}/limit-100x100-webp/sec.webp")
lw_img = Vips::Image.new_from_buffer(legacy_webp_bytes, "")
raise "legacy webp served #{lw_img.width}x#{lw_img.height}" unless lw_img.width == 100 && lw_img.height == 50
raise "legacy lookup created new rows" unless ActiveStorage::VariantRecord.count == before_count

# 4d. Forged / unsigned-unprocessed / tampered / Rails-minted unknown keys ALL redirect to original blob
#     with ZERO new variant records and ZERO libvips processing!
tampered = ch_sec.thumbnail.find_variation(:card).encode + "tamper"
bad_keys = [
  "limit-100x100-png%5Bcompression%3D0%2Cinterlace%5D",
  "limit-500x500-webp",
  "fill-6000x6000-webp",
  tampered,
  "eyJfcmFpbHMiOnsiZGF0YSI6eyJyZXNpemUiOlsxMCwxMF19fX0=--deadbeef",
]
bad_keys.each do |bad_key|
  c_before = ActiveStorage::VariantRecord.count
  body = follow.call("/rails/active_storage/representations/redirect/#{sid}/#{bad_key}/sec.png")
  raise "forged key #{bad_key} did not serve original bytes" unless body == png400
  raise "forged key #{bad_key} created variant record!" unless ActiveStorage::VariantRecord.count == c_before
end

# 4e. Previewable blob (video) Step 2/Step 3:
#     Stub Previewer.poster to return png400 and count invocations.
poster_calls = 0
ActiveStorage::Previewer.define_singleton_method(:poster) do |_path|
  poster_calls += 1
  png400
end
ch_vid = Channel.create!(name: "Video")
ch_vid.thumbnail.attach("fake-mp4-bytes", "clip.mp4", "video/mp4")
vblob = ch_vid.thumbnail.blob
vsid = vblob.signed_id

# Unsigned forged/unknown key on previewable blob: serves identity poster (1 poster draw), 0 variant records!
c_before = ActiveStorage::VariantRecord.count
body1 = follow.call("/rails/active_storage/representations/redirect/#{vsid}/limit-500x500-webp/clip.png")
raise "previewable Step 3 did not serve identity poster" unless body1 == png400
raise "previewable Step 3 created variant record" unless ActiveStorage::VariantRecord.count == c_before
raise "poster_calls expected 1, got #{poster_calls}" unless poster_calls == 1

# Second forged key on already-posted video: 0 extra poster calls, 0 variant records!
body2 = follow.call("/rails/active_storage/representations/redirect/#{vsid}/fill-6000x6000-webp/clip.png")
raise "previewable Step 3 repeat failed" unless body2 == png400
raise "previewable Step 3 re-ran poster" unless poster_calls == 1
raise "previewable Step 3 repeat created variant" unless ActiveStorage::VariantRecord.count == c_before

# Pre-existing legacy variant on poster IS served read-only via Step 2!
poster_blob = ActiveStorage::Preview.new(vblob, nil).image.blob
ActiveStorage::VariantWithRecord.new(poster_blob, ActiveStorage::Variation.new("legacy", 100, 100, "webp")).process
c_before = ActiveStorage::VariantRecord.count
body3 = follow.call("/rails/active_storage/representations/redirect/#{vsid}/limit-100x100-webp/clip.webp")
v3_img = Vips::Image.new_from_buffer(body3, "")
raise "previewable Step 2 legacy served #{v3_img.width}x#{v3_img.height}" unless v3_img.width == 100 && v3_img.height == 50
raise "previewable Step 2 created new variant" unless ActiveStorage::VariantRecord.count == c_before

puts "variants + vips + security passed"
"##,
        )
        .assert_passes();
}

#[test]
fn attached_attachment_lazy_preloaded_staged_and_pending_purge() {
    app()
        .run_ruby(
            r##"
require "vips"
require_relative "app/models/channel"

ActiveJob.enqueue_without_running
png = Vips::Image.black(200, 100, bands: 3).cast(:uchar).write_to_buffer(".png")

# 1. Unattached -> nil
empty = Channel.create!(name: "Empty")
raise "unattached should be nil" unless empty.thumbnail.attachment.nil?

# 2. Staged before save (both writer and direct attach) -> OneAttachment with id.nil?
unsaved1 = Channel.new(name: "Unsaved1")
unsaved1.thumbnail.attach(png, "staged1.png", "image/png")
att_s1 = unsaved1.thumbnail.attachment
raise "staged attach should return OneAttachment" if att_s1.nil?
raise "staged attachment id must be nil, got #{att_s1.id.inspect}" unless att_s1.id.nil?
raise "staged attachment name wrong: #{att_s1.name.inspect}" unless att_s1.name == "thumbnail"
raise "staged attachment record mismatch" unless att_s1.record.equal?(unsaved1)
raise "staged attachment blob missing" if att_s1.blob.nil?

blob_w = ActiveStorage::Blob.create_and_upload!(png, "staged2.png", "image/png")
unsaved2 = Channel.new(name: "Unsaved2")
unsaved2.thumbnail = blob_w
att_s2 = unsaved2.thumbnail.attachment
raise "writer-staged attachment missing" if att_s2.nil?
raise "writer-staged id must be nil" unless att_s2.id.nil?
raise "writer-staged blob mismatch" unless att_s2.blob.id == blob_w.id

# 3. Persisted lazy read -> OneAttachment with Integer id, record, variant(:card), variant(transformations)
ch = Channel.create!(name: "Attached")
ch.thumbnail.attach(png, "hero.png", "image/png")
att = ch.thumbnail.attachment
raise "persisted attachment nil" if att.nil?
raise "persisted attachment id not Integer: #{att.id.inspect}" unless att.id.is_a?(Integer) && att.id > 0
raise "name wrong" unless att.name == "thumbnail"
raise "record_type wrong" unless att.record_type == "Channel"
raise "record_id wrong" unless att.record_id == ch.id
raise "blob_id wrong" unless att.blob_id == ch.thumbnail.blob.id
raise "record mismatch" unless att.record.equal?(ch)
raise "filename wrong" unless att.filename.to_s == "hero.png"
raise "content_type wrong" unless att.content_type == "image/png"
raise "image? wrong" unless att.image? && att.variable? && att.representable? && !att.video? && !att.audio?

url1 = Channel.variant_url_via_attachment(ch.thumbnail, :card)
raise "variant url via attachment wrong: #{url1.inspect}" unless url1.include?("/rails/active_storage/representations/redirect/")
url2 = Channel.variant_url_via_transformations(ch.thumbnail, :card)
raise "variant url via transformations mismatch: #{url1} vs #{url2}" unless url1 == url2

# 4. Preloaded via with_attached_thumbnail -> attachment.record is loaded record
preloaded = Channel.with_attached_thumbnail.where(id: ch.id).to_a.first
p_att = preloaded.thumbnail.attachment
raise "preloaded attachment nil" if p_att.nil?
raise "preloaded attachment id mismatch" unless p_att.id == att.id
raise "preloaded attachment record mismatch" unless p_att.record.equal?(preloaded)
raise "preloaded dynamic reflect failed" unless Channel.reflect_variant_width(preloaded.thumbnail, :player) == 1280

# 5. Unsaved `record.thumbnail = nil` (N6 & P4):
#    BEFORE save: attached? == false, attachment == nil, blob == nil, url == nil!
ch.thumbnail = nil
raise "attached? must be false on pending purge" if ch.thumbnail.attached?
raise "attachment must be nil on pending purge" unless ch.thumbnail.attachment.nil?
raise "blob must be nil on pending purge" unless ch.thumbnail.blob.nil?
raise "url must be nil on pending purge" unless ch.thumbnail.url.nil?
raise "attachment_changes should record nil purge" unless ch.attachment_changes.key?("thumbnail") && ch.attachment_changes["thumbnail"].nil?

# Reload restores the still-persisted attachment before save
ch.reload
raise "reload must restore attached?" unless ch.thumbnail.attached?
raise "reload must restore attachment" if ch.thumbnail.attachment.nil?

# Save after = nil actually purges
ch.thumbnail = nil
ch.save!
raise "save! after = nil must purge" if ch.reload.thumbnail.attached?
raise "attachment after purge must be nil" unless ch.thumbnail.attachment.nil?

# 6. Direct purge -> attachment nil
ch.thumbnail.attach(png, "again.png", "image/png")
raise "re-attach failed" if ch.thumbnail.attachment.nil?
ch.thumbnail.purge
raise "after purge attachment must be nil" unless ch.thumbnail.attachment.nil?

puts "attached#attachment passed"
"##,
        )
        .assert_passes();
}

#[test]
fn reflect_on_attachment_and_reflect_on_all_attachments() {
    app()
        .run_ruby(
            r##"
require "vips"
require_relative "app/models/channel"
require_relative "app/models/base_channel"
require_relative "app/models/featured_channel"
require_relative "app/models/sub_channel"

ActiveJob.enqueue_without_running

# Symbol & String lookup
r_sym = Channel.reflect_on_attachment(:thumbnail)
r_str = Channel.reflect_on_attachment("thumbnail")
raise "symbol lookup nil" if r_sym.nil?
raise "string lookup nil" if r_str.nil?
raise "name wrong" unless r_sym.name == :thumbnail && r_str.name == :thumbnail
raise "macro wrong" unless r_sym.macro == :has_one_attached
raise "unknown should be nil" unless Channel.reflect_on_attachment(:nonexistent).nil?

# Symbol-keyed named_variants, transformations, preprocessed, saver: { strip: false }
nv = r_sym.named_variants
raise "named_variants keys not symbols" unless nv.keys.all? { |k| k.is_a?(Symbol) }

player = nv[:player]
raise "missing :player" if player.nil?
raise "player preprocessed should be true" unless player.preprocessed == true
raise ":preprocessed leaked into transformations" if player.transformations.key?(:preprocessed)
raise "player resize_to_fill wrong" unless player.transformations.fetch(:resize_to_fill) == [1280, 720]
raise "player format wrong" unless player.transformations.fetch(:format) == :webp
raise "player saver strip wrong" unless player.transformations[:saver][:strip] == true
raise "player saver quality wrong" unless player.transformations[:saver][:quality] == 80

pre_false = nv[:limit_pre_false]
raise "preprocessed false wrong: #{pre_false.preprocessed.inspect}" unless pre_false.preprocessed == false

plain = nv[:limit_webp]
raise "omitted preprocessed should be nil: #{plain.preprocessed.inspect}" unless plain.preprocessed.nil?
raise "omitted saver should not have key?(:saver)" if plain.transformations.key?(:saver)

# N8: saver: { strip: false } MUST preserve key?(:saver) == true and [:saver][:strip] == false!
sf = nv[:limit_strip_false]
raise "strip: false lost key?(:saver)" unless sf.transformations.key?(:saver)
saver_opts = sf.transformations[:saver]
raise "strip: false lost key?(:strip)" unless saver_opts.key?(:strip)
raise "strip: false value wrong: #{saver_opts[:strip].inspect}" unless saver_opts[:strip] == false
raise "strip: false fetch wrong: #{saver_opts.fetch(:strip).inspect}" unless saver_opts.fetch(:strip) == false
raise "strip: false should not have quality" if saver_opts.key?(:quality)

# resize_to_fit reports :resize_to_fit
fit = nv[:fit_webp]
raise "fit_webp missing :resize_to_fit" unless fit.transformations.key?(:resize_to_fit)
raise "fit_webp dims wrong" unless fit.transformations.fetch(:resize_to_fit) == [100, 100]

# Duplicate variant name last-wins deduplication
dup = nv[:dup_v]
raise "dup_v did not keep last: #{dup.transformations[:resize_to_limit].inspect}" unless dup.transformations[:resize_to_limit] == [60, 60]
raise "dup_v format wrong" unless dup.transformations[:format] == :webp

# has_many_attached reported with :has_many_attached macro and empty named_variants
gallery = Channel.reflect_on_attachment(:gallery)
raise "gallery reflection nil" if gallery.nil?
raise "gallery macro wrong" unless gallery.macro == :has_many_attached
raise "gallery named_variants not empty" unless gallery.named_variants.empty?

# reflect_on_all_attachments
all_ch = Channel.reflect_on_all_attachments
raise "Channel attachments wrong: #{all_ch.map(&:name).inspect}" unless all_ch.map(&:name) == [:thumbnail, :cover, :gallery]

# Subclass inheritance & override (abstract base merge + STI subclass inheritance)
all_feat = FeaturedChannel.reflect_on_all_attachments
raise "FeaturedChannel attachments wrong: #{all_feat.map(&:name).inspect}" unless all_feat.map(&:name) == [:thumbnail, :cover, :gallery, :badge]
raise "FeaturedChannel inherited :thumbnail wrong" unless FeaturedChannel.reflect_on_attachment(:thumbnail).named_variants[:player].transformations.fetch(:resize_to_fill) == [1280, 720]
feat_cover = FeaturedChannel.reflect_on_attachment(:cover)
raise "FeaturedChannel did not override :cover" unless feat_cover.named_variants.key?(:hero) && !feat_cover.named_variants.key?(:small)
raise "FeaturedChannel :hero dims wrong" unless feat_cover.named_variants[:hero].transformations.fetch(:resize_to_fill) == [300, 200]
raise "FeaturedChannel :badge missing" unless FeaturedChannel.reflect_on_attachment(:badge).macro == :has_one_attached
raise "SubChannel STI did not inherit Channel attachments" unless SubChannel.reflect_on_all_attachments.map(&:name) == [:thumbnail, :cover, :gallery]

# Dynamic attachment.record.class.reflect_on_attachment(attachment.name)
png = Vips::Image.black(50, 50, bands: 3).cast(:uchar).write_to_buffer(".png")
ch = Channel.create!(name: "Dyn")
ch.thumbnail.attach(png, "a.png", "image/png")
w = Channel.reflect_variant_width(ch.thumbnail, :player)
raise "dynamic reflect width wrong: #{w.inspect}" unless w == 1280

puts "reflect_on_attachment passed"
"##,
        )
        .assert_passes();
}

#[test]
fn preprocessed_transform_job_commit_rollback_reload_and_drain() {
    app()
        .run_ruby(
            r##"
require "vips"
require_relative "app/models/channel"

png = Vips::Image.black(200, 100, bands: 3).cast(:uchar).write_to_buffer(".png")

# Helper to count recorded TransformJob enqueues during a block (length delta,
# matching ActiveJob.performed's per-thread append-only log).
count_transform_enqueues = ->(&blk) do
  before = ActiveJob.performed.count { |j| j == "ActiveStorage::TransformJob" }
  blk.call
  ActiveJob.performed.count { |j| j == "ActiveStorage::TransformJob" } - before
end

# 1. ActiveJob.enqueue_only (enqueue_without_running): save! enqueues TransformJob on commit, NOT on rollback!
ActiveJob.enqueue_without_running
ActiveJob.clear_held

# 1a. Rolled-back save! does NOT enqueue TransformJob
n_rb_save = count_transform_enqueues.call do
  ActiveRecord::Base.transaction do
    b = ActiveStorage::Blob.create_and_upload!(png, "rb_save.png", "image/png")
    Channel.create!(name: "RB", thumbnail: b)
    raise ActiveRecord::Rollback
  end
end
raise "rollback on save! enqueued TransformJob: #{n_rb_save}" unless n_rb_save == 0

# 1b. Committed save! enqueues TransformJob exactly once (only :player has preprocessed: true)
ch = nil
n_ok_save = count_transform_enqueues.call do
  b1 = ActiveStorage::Blob.create_and_upload!(png, "ok_save.png", "image/png")
  ch = Channel.create!(name: "OK", thumbnail: b1)
end
raise "commit on save! expected 1 TransformJob, got #{n_ok_save}" unless n_ok_save == 1
raise "enqueue_only should hold rather than process" unless ActiveStorage::VariantRecord.count == 0

# Performing held jobs processes the :player variant!
ActiveJob.perform_held([])
raise "perform_held should create 1 variant record" unless ActiveStorage::VariantRecord.count == 1

# 2. Direct `transaction { r.thumbnail.attach(f); raise ActiveRecord::Rollback }` does NOT enqueue!
ActiveJob.clear_held
b2 = ActiveStorage::Blob.create_and_upload!(png, "rb_attach.png", "image/png")
n_rb_attach = count_transform_enqueues.call do
  ActiveRecord::Base.transaction do
    ch.thumbnail.attach(b2)
    raise ActiveRecord::Rollback
  end
end
raise "rollback on direct attach enqueued TransformJob: #{n_rb_attach}" unless n_rb_attach == 0

# 3. `transaction { r.update!(thumbnail: f); r.reload }` STILL enqueues on commit (N7!)
ActiveJob.clear_held
b3 = ActiveStorage::Blob.create_and_upload!(png, "reload_commit.png", "image/png")
n_reload_commit = count_transform_enqueues.call do
  ActiveRecord::Base.transaction do
    ch.update!(thumbnail: b3)
    ch.reload
  end
end
raise "update! + reload inside transaction dropped TransformJob: #{n_reload_commit}" unless n_reload_commit == 1
ActiveJob.perform_held([])
raise "reload-commit TransformJob did not process variant" unless ch.reload.thumbnail.variant(:player).processed?

# 4. Attaching the same blob twice does NOT double-enqueue!
ActiveJob.clear_held
n_reattach = count_transform_enqueues.call do
  ch.thumbnail.attach(b3)
end
raise "re-attaching same blob double-enqueued: #{n_reattach}" unless n_reattach == 0

# 5. Non-representable blob (text/plain) is skipped!
ActiveJob.clear_held
n_txt = count_transform_enqueues.call do
  txt_blob = ActiveStorage::Blob.create_and_upload!("hello text", "notes.txt", "text/plain")
  Channel.create!(name: "Txt", thumbnail: txt_blob)
end
raise "non-representable blob enqueued TransformJob: #{n_txt}" unless n_txt == 0

# 6. ActiveJob.drain_registered: queues onto drain instead of running synchronously!
ActiveJob.run_enqueued
ActiveJob.register_drain
ActiveJob.clear_held
vcount_before = ActiveStorage::VariantRecord.count
n_drain = count_transform_enqueues.call do
  b4 = ActiveStorage::Blob.create_and_upload!(png, "drain.png", "image/png")
  Channel.create!(name: "Drain", thumbnail: b4)
end
raise "drain mode expected 1 recorded TransformJob, got #{n_drain}" unless n_drain == 1
raise "drain mode ran synchronously instead of queueing!" unless ActiveStorage::VariantRecord.count == vcount_before
# Drain the queued work
ActiveJob.drain
raise "drain did not process variant!" unless ActiveStorage::VariantRecord.count == vcount_before + 1
ActiveJob::DRAINED.clear

puts "preprocessed TransformJob lifecycle passed"
"##,
        )
        .assert_passes();
}
