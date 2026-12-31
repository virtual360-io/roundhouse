# Run the same closed read directly on the original Ruby source.
require "set"
require_relative "../../runtime/ruby/active_record/relation"

module ActiveRecord
  def self.adapter = self
  def self.escape_value(value) = Integer(value).to_s
  def self.quote_column_name(name) = %("#{name.gsub('"', '""')}")
end

class Article
  def self.primary_key = "id"
  def self._table_sql = "entries"
  def self._sti_type_names = []
  def self._columns_sql = "id, title, subtitle, published, rank"

  def self._hydrate_all(sql)
    puts sql
    rows = IO.popen(["sqlite3", "-batch", "entries.db", sql], &:readlines)
    raise sql unless $?.success?
    rows
  end
end

visited = Set.new
TracePoint.new(:call) do |event|
  visited << event.method_id if event.defined_class == ActiveRecord::Relation
end.enable do
  root = ActiveRecord::Relation.new(Article, false)
  filtered = root.where("id = ?", 7)
  scoped = filtered.where("rank >= ? AND rank < ?", -1, 1)
  raise unless scoped.first
  missing = root.where("id = ?", 9)
  raise if missing.first
  raise unless missing.to_a.empty?
  raise if missing.first
  rows = root.where("id >= ?", 7)
  raise unless rows.first.start_with?("7|")
  rows.to_a.clear
  raise unless rows.first && rows.to_a.length == 2
  system("sqlite3", "entries.db", "UPDATE entries SET title='edited' WHERE id=7", exception: true)
  raise unless filtered.first.include?("edited")
  raise unless root.where("id = ?", 7).first.include?("edited")
  raise unless scoped.first.include?("edited")
end
File.write("trace.txt", visited.to_a.sort.join(" "))
