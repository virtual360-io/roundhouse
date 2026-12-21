# frozen_string_literal: true
# CRuby-only ActiveRecord::Relation extensions: enumerable terminals,
# record-valued IN lists, and `order_values` as the Arel orderings that
# live beside them on this overlay (`arel_predicates.rb`).
#
# Lives on the CRuby overlay, not shared runtime/ruby/active_record/
# relation.rb: the IN-list coercion dispatches on
# is_a?(ActiveRecord::Base) — exactly the shape the typed shared
# runtime refuses (see the monomorphic-API rule). When lobsters comes
# up on another target, that target grows its own variant.
# (`Relation#+` lived here too until it moved to the shared runtime.)
module ActiveRecord
  class Relation
    # Enumerable terminal Rails relations answer via to_a delegation;
    # lobsters' Comment.arrange_for_user groups its ordered relation by
    # parent id.
    def group_by(&block)
      to_a.group_by(&block)
    end

    # query_methods.rb `order_values`: each `order` argument as Rails'
    # `preprocess_order_args` keeps it. A Symbol or a Hash key is the
    # Ascending/Descending of the column's attribute, a node is the node,
    # a String the String as written. The relation keeps rendered SQL
    # (`@orders`), so the terms an `order` call rendered remember what it
    # was given, keyed by the very String it pushed: a term rebuilt from
    # SQL (`reverse_order`'s) answers its SQL.
    def order_values
      known = @order_nodes || {}
      @orders.flat_map { |term| known[term] || [term] }
    end

    alias_method :order_term_sql, :order_term

    # The ordering's SQL, as before, and what Rails holds for it. A fresh
    # Hash each time: a spawned relation shares the receiver's ivars.
    def order_term(part)
      sql = order_term_sql(part)
      known = {}.compare_by_identity
      known.update(@order_nodes) unless @order_nodes.nil?
      known[sql] = order_nodes(part)
      @order_nodes = known
      sql
    end

    alias_method :order_parts_sql!, :order_parts!

    # Rails flattens `order` / `reorder` arguments, so a list read back
    # from `order_values` orders a relation again.
    def order_parts!(parts)
      order_parts_sql!(parts.flatten)
    end

    alias_method :copy_query_state_sql_to, :copy_query_state_to

    # A relation built from a scope (`Model.all` under `scoping`) is
    # Rails' clone of it, orderings included: the nodes go with the SQL
    # terms they describe. Shared, as `order_term` replaces the Hash
    # rather than writing into it.
    def copy_query_state_to(target)
      copy_query_state_sql_to(target)
      target.take_order_nodes(@order_nodes)
    end

    def take_order_nodes(nodes)
      @order_nodes = nodes
      self
    end

    private

    def order_nodes(part)
      if part.is_a?(Symbol)
        [order_attribute(part).asc]
      elsif part.is_a?(Hash)
        part.flat_map do |column, direction|
          if direction.is_a?(Hash)
            direction.map { |field, dir| order_node(Arel::Table.new(column.to_s).attribute(field.to_s), dir) }
          else
            [order_node(order_attribute(column), direction)]
          end
        end
      else
        [part]
      end
    end

    # `order_column`: the model's column, or a named table's
    # (`order("stories.id": :desc)`).
    def order_attribute(column)
      table, _, name = column.to_s.rpartition(".")
      table.empty? ? @model.arel_table.attribute(name) : Arel::Table.new(table).attribute(name)
    end

    def order_node(attribute, direction)
      direction.to_s.downcase == "desc" ? attribute.desc : attribute.asc
    end

    # Rails casts an ActiveRecord object used as a condition value to its
    # id (`where(story_id: [<Story rows>, 7])` → `IN (3, 5, 7)`). The
    # shared escape_list feeds values straight to the adapter, which only
    # knows scalars — so the record→id cast happens here, on the overlay.
    def escape_list(vals, separator = ", ")
      out = []
      vals.each do |v|
        v = v._primary_key_value if v.is_a?(ActiveRecord::Base)
        out << ActiveRecord.adapter.escape_value(v)
      end
      out.join(separator)
    end

    # Public, as the shared method it replaces is.
    public

    # Rails' HomogeneousIn of plain Integers. When every value is an Integer
    # inside the column's limit (4 bytes, or 8 for any other limit), the
    # shared walk keeps each as given: the list is written from them
    # directly, without an IntegerKeyCast and two Arrays per call. A preload
    # writes one such list per association (40 ids on a Campfire page).
    # Anything else (nil, a Range, a String, a Float, a value out of range,
    # an empty list) takes the shared walk.
    alias_method :rh_shared_integer_list_predicate, :integer_list_predicate

    def integer_list_predicate(qcol, vals, limit)
      unless vals.empty?
        max = limit == 4 ? 2147483647 : 9223372036854775807
        min = -max - 1
        return "#{qcol} IN (#{escape_list(vals)})" if vals.all? { |x| x.instance_of?(Integer) && x >= min && x <= max }
      end
      rh_shared_integer_list_predicate(qcol, vals, limit)
    end

    # Rails' `FinderMethods#find`: with a block, delegates to Enumerable#find
    # over the loaded records (`columns.find { |c| c.role == "todo" }`);
    # without a block, delegates to the primary-key finder (supporting
    # multi-arg `find(1, 2)` and zero-arg `RecordNotFound`).
    alias_method :rh_shared_find, :find

    def find(*args, &block)
      return to_a.find(*args, &block) if block
      return rh_shared_find(args[0]) if args.length == 1
      return rh_shared_find(args) if args.length > 1
      rh_shared_find(nil)
    end

    # Rails' `QueryMethods#select`: with a block and no column specs, delegates
    # to `Enumerable#select` over the loaded records (`rel.select { |r| ... }`);
    # otherwise delegates to the SQL projection in the shared Relation.
    alias_method :rh_shared_select, :select

    def select(*specs, &block)
      return to_a.select(&block) if specs.empty? && block_given?
      rh_shared_select(*specs)
    end

    # Rails' `ActiveRecord::Relation#explain`: runs EXPLAIN QUERY PLAN (SQLite)
    # or EXPLAIN (PostgreSQL) on the relation's SQL and returns a readable plan.
    def explain
      sql = to_sql
      plan_sql = if defined?(Db) && Db.respond_to?(:adapter_name) && Db.adapter_name.to_s == "postgresql"
        "EXPLAIN #{sql}"
      else
        "EXPLAIN QUERY PLAN #{sql}"
      end
      rows = ActiveRecord.adapter.select_rows(plan_sql)
      lines = ["EXPLAIN for: #{sql}"]
      rows.each { |row| lines << Array(row).join("|") }
      lines.join("\n")
    end

    # Rails' `FinderMethods#first(limit = nil)` and `#last(limit = nil)`:
    # the shared runtime splits counted forms into `first_n` / `last_n` for
    # strict targets, while dynamic call sites and tests invoke `first(n)` /
    # `last(n)` directly on CRuby.
    alias_method :rh_shared_first, :first

    def first(limit = nil)
      limit.nil? ? rh_shared_first : first_n(limit)
    end

    alias_method :rh_shared_last, :last

    def last(limit = nil)
      limit.nil? ? rh_shared_last : last_n(limit)
    end

    # Rails resolves `belongs_to` association names passed to `where` / `find_by` /
    # `where.not` (`where(user: u)`, `where(column: [c1, c2])`, `where(owner: poly)`)
    # into their foreign-key (and polymorphic `*_type`) columns. Lowering rewrites
    # statically-typed call sites; dynamic hashes and test-side calls arrive here.
    alias_method :rh_shared_where_args!, :where_args!

    def where_args!(condition, args)
      if condition.is_a?(String) && args.length == 1 && args[0].is_a?(Hash)
        return rh_shared_where_args!(ActiveRecord::Base.sanitize_sql([condition, args[0]]), [])
      end
      rh_shared_where_args!(resolve_belongs_to_conditions(condition), args)
    end

    alias_method :rh_shared_not, :not

    def not(condition = nil, *args)
      rh_shared_not(resolve_belongs_to_conditions(condition), *args)
    end

    # `find_by`, `find_by!`, `find_or_initialize_by`, `find_or_create_by`, and
    # `exists?` borrow a predicate through `add_condition` / `hash_conditions`,
    # bypassing `where_args!`. Resolving here too covers every finder entry point.
    alias_method :rh_shared_add_condition, :add_condition

    def add_condition(condition, args, negate)
      if condition.is_a?(String) && args.length == 1 && args[0].is_a?(Hash)
        return rh_shared_add_condition(ActiveRecord::Base.sanitize_sql([condition, args[0]]), [], negate)
      end
      rh_shared_add_condition(resolve_belongs_to_conditions(condition), args, negate)
    end

    alias_method :rh_shared_hash_conditions, :hash_conditions

    def hash_conditions(hash)
      rh_shared_hash_conditions(resolve_belongs_to_conditions(hash))
    end

    # Multi-statement grouped relations (`rel = Model.group(:a); rel.count(:b)`)
    # still lower to `count_of(:b)`; on CRuby, dispatch to `group_count_of`
    # instead of raising `NotImplementedError`.
    alias_method :rh_shared_count_of, :count_of

    def count_of(column)
      return group_count_of(column) unless @groups.empty?
      rh_shared_count_of(column)
    end
    # Rails' 2-argument `from(subquery, alias_name)` where `subquery` may be a
    # Relation or SQL string. The shared `from` takes a single String for strict
    # targets; CRuby widens it here without adding union dispatch to Spinel.
    alias_method :rh_shared_from, :from
    alias_method :rh_shared_from!, :from!

    def from(source, subquery_name = nil)
      spawn.from!(source, subquery_name)
    end

    def from!(source, subquery_name = nil)
      if source.is_a?(ActiveRecord::Relation)
        alias_name = subquery_name.nil? ? @table : subquery_name.to_s
        quoted = ActiveRecord.adapter.quote_column_name(alias_name)
        return rh_shared_from!("(#{source.to_sql}) #{quoted}")
      end
      if !subquery_name.nil? && !source.nil?
        quoted = ActiveRecord.adapter.quote_column_name(subquery_name.to_s)
        return rh_shared_from!("(#{source}) #{quoted}")
      end
      rh_shared_from!(source)
    end

    # Rails' `where.missing(:assoc)` / `where.associated(:assoc)`. Zero-arg
    # `where` returns a spawned Relation, so `.missing(...)` / `.associated(...)`
    # land directly on the Relation and consult the per-model `_missing_join`
    # table synthesized at Ruby emit time.
    def missing(*assocs)
      spawn.missing!(*assocs)
    end

    def missing!(*assocs)
      unload_records
      assocs.flatten.each do |assoc|
        spec = @model.respond_to?(:_missing_join) ? @model._missing_join(assoc.to_sym) : nil
        raise ArgumentError, "Association named '#{assoc}' was not found on #{@model.name}" if spec.nil?
        joins!(spec[0])
        where_args!("#{spec[1]} IS NULL", [])
      end
      self
    end

    def associated(*assocs)
      spawn.associated!(*assocs)
    end

    def associated!(*assocs)
      unload_records
      assocs.flatten.each do |assoc|
        spec = @model.respond_to?(:_missing_join) ? @model._missing_join(assoc.to_sym) : nil
        raise ArgumentError, "Association named '#{assoc}' was not found on #{@model.name}" if spec.nil?
        joins!(spec[0])
        where_args!("#{spec[1]} IS NOT NULL", [])
      end
      self
    end

    # Enumerator parity when Enumerable/Relation iterators are called without a block
    # (e.g. `board.columns.each.with_index(1)`, `cards.map.with_index`).
    alias_method :rh_shared_each, :each
    def each(&block)
      return to_a.each unless block_given?
      rh_shared_each(&block)
    end

    alias_method :rh_shared_map, :map
    def map(&block)
      return to_a.map unless block_given?
      rh_shared_map(&block)
    end
    alias_method :collect, :map

    alias_method :rh_shared_reject, :reject
    def reject(&block)
      return to_a.reject unless block_given?
      rh_shared_reject(&block)
    end

    alias_method :rh_shared_find_each, :find_each
    def find_each(start: nil, finish: nil, batch_size: 1000, error_on_ignore: nil, order: :asc, &block)
      return enum_for(:find_each, start: start, finish: finish, batch_size: batch_size, error_on_ignore: error_on_ignore, order: order) unless block_given?
      rel = self
      pk = "#{@table}.#{@model.primary_key}"
      rel = rel.where("#{pk} >= ?", start) unless start.nil?
      rel = rel.where("#{pk} <= ?", finish) unless finish.nil?
      rel.send(:rh_shared_find_each, order: order, &block)
    end

    alias_method :rh_shared_detect, :detect
    def detect(&block)
      return to_a.detect unless block_given?
      rh_shared_detect(&block)
    end

    alias_method :rh_shared_filter_map, :filter_map
    def filter_map(&block)
      return to_a.filter_map unless block_given?
      rh_shared_filter_map(&block)
    end

    alias_method :rh_shared_flat_map, :flat_map
    def flat_map(&block)
      return to_a.flat_map unless block_given?
      rh_shared_flat_map(&block)
    end

    alias_method :rh_shared_sort_by, :sort_by
    def sort_by(&block)
      return to_a.sort_by unless block_given?
      rh_shared_sort_by(&block)
    end

    alias_method :rh_shared_index_by, :index_by
    def index_by(&block)
      return enum_for(:index_by) unless block_given?
      rh_shared_index_by(&block)
    end

    alias_method :rh_shared_partition, :partition
    def partition(&block)
      return to_a.partition unless block_given?
      rh_shared_partition(&block)
    end

    alias_method :rh_shared_each_with_index, :each_with_index
    def each_with_index(&block)
      return to_a.each_with_index unless block_given?
      rh_shared_each_with_index(&block)
    end

    alias_method :rh_shared_each_with_object, :each_with_object
    def each_with_object(memo, &block)
      return to_a.each_with_object(memo) unless block_given?
      rh_shared_each_with_object(memo, &block)
    end

    alias_method :rh_shared_all?, :all?
    def all?(&block)
      return to_a.all? unless block_given?
      rh_shared_all?(&block)
    end

    # Array-style indexing, `count(col_or_item)`, `sum { ... }`, and JSON serialization.
    def [](*args)
      to_a[*args]
    end

    alias_method :rh_shared_count, :count
    def count(*args, &block)
      if args.empty?
        rh_shared_count(&block)
      elsif args.length == 1 && !block && (args[0].is_a?(Symbol) || args[0].is_a?(String))
        count_of(args[0])
      else
        to_a.count(*args, &block)
      end
    end

    alias_method :rh_shared_sum, :sum
    alias_method :rh_shared_sum_integer, :sum_integer

    def sum(*args, &block)
      return to_a.sum(*args, &block) if block
      return to_a.sum if args.empty?
      expr = args[0]
      if @groups.length > 0
        return {} if @null
        return grouped_sum(expr, false)
      end
      rh_shared_sum(expr)
    end

    def sum_integer(expr)
      if @groups.length > 0
        return {} if @null
        return grouped_sum(expr, true)
      end
      rh_shared_sum_integer(expr)
    end

    def grouped_sum(expr, integer_only)
      names = []
      selects = []
      @groups.each_with_index do |group, index|
        name = "__rh_group_#{index}"
        names << name
        selects << "#{group} AS #{name}"
      end
      expr_name = expr.to_s
      term = expr.is_a?(Symbol) ? aggregate_column(expr_name) : expr_name
      dist = @distinct && !(expr.is_a?(String) && expr_name.match?(/\bdistinct[\s(]/i)) ? "DISTINCT " : ""
      selects << "SUM(#{dist}#{term}) AS value"
      selects.unshift(@select_sql) if @havings.length > 0 && !@select_sql.nil?
      scoped = select(selects.join(", "))
      scoped.clear_ordering
      rows = ActiveRecord.adapter.select_rows(scoped.bound_sql)
      grouped = {}
      rows.each do |row|
        key_values = []
        names.each_with_index do |name, index|
          value = row[name]
          group = @groups[index]
          group_column = schema_group_column(group)
          key_values << (group_column.nil? ? value : cast_schema_value(value, group_column))
        end
        key = names.length == 1 ? key_values[0] : key_values
        raw_val = row["value"]
        grouped[key] = if integer_only
          raw_val.nil? ? 0 : raw_val.to_i
        elsif raw_val.nil?
          0
        elsif raw_val.is_a?(Integer)
          raw_val
        else
          raw_val.to_f
        end
      end
      grouped
    end
    private :grouped_sum

    # Rails' `unscope(*args)`: accepts positional part symbols and/or `where:`.
    alias_method :rh_shared_unscope, :unscope

    def unscope(*parts, **kwargs)
      rel = unloaded_spawn
      parts.each do |part|
        if part.is_a?(Hash)
          part.each do |k, v|
            if k.to_sym == :where
              rel = rel.unscope!(where: v)
            else
              rel.send(:unscope_cruby_part!, k.to_sym)
            end
          end
        else
          rel.send(:unscope_cruby_part!, part.to_sym)
        end
      end
      kwargs.each do |k, v|
        if k.to_sym == :where
          rel = rel.unscope!(where: v)
        else
          rel.send(:unscope_cruby_part!, k.to_sym)
        end
      end
      rel
    end

    def unscope_cruby_part!(part)
      case part
      when :where, :order, :limit, :offset
        unscope_part!(part)
      when :group
        own_lists
        @groups = []
      when :having
        own_lists
        @havings = []
      when :select
        @select_sql = nil
      when :distinct
        @distinct = false
      when :joins
        own_lists
        @joins = []
      when :includes, :preload, :eager_load
        own_lists
        @includes = []
      when :from
        @from = nil
      when :lock, :readonly
        nil
      else
        raise ArgumentError, "Called unscope() with invalid unscoping argument ':#{part}'"
      end
      self
    end
    private :unscope_cruby_part!

    # Rails' `ActiveRecord::Relation#first_or_create!(attributes = nil, &block)`.
    def first_or_create!(attributes = nil, &block)
      record = first
      return record unless record.nil?
      created = @model.new(scope_attributes.merge(attributes || {}))
      yield created if block_given?
      created.save!
      created
    end

    def as_json(options = nil)
      to_a.map { |rec| rec.as_json(options) }
    end

    def to_json(*args)
      to_a.map { |rec| rec.as_json }.to_json(*args)
    end

    # Wrap a direct `has_many` reader's materialized rows in an Array-backed,
    # owner-bound `ActiveRecord::Associations::CollectionProxy` so callers keep
    # folded SQL reads, `is_a?(Array)` / `equal?` identity on preloaded caches,
    # and zero extra queries on iteration/size/empty? while dynamic chaining
    # (`where`, `find_by`, scopes, `select`, `build`, `<<`) works as in Rails.
    def self._association_proxy(model, fk_col, owner_id, owner, assoc_name, rows, type_col = nil, type_val = nil, unscope_fk = false)
      if rows.is_a?(ActiveRecord::Associations::CollectionProxy) &&
          rows._assoc_owner.equal?(owner) && rows._assoc_name == assoc_name
        return rows
      end
      if rows.is_a?(ActiveRecord::Relation)
        rows._attach_association_owner(owner, assoc_name, fk_col, type_col, type_val)
        return rows
      end
      unsaved = owner_id.nil? || (owner_id == 0 && owner.respond_to?(:new_record?) && owner.new_record?)
      rel = if unsaved
        ActiveRecord::Relation.new(model).none
      else
        base = ActiveRecord::Relation.new(model)
        base = base.unscope(where: fk_col) if unscope_fk
        conds = { fk_col => owner_id }
        conds[type_col] = type_val unless type_col.nil?
        base.where(conds)
      end
      rel._attach_association_owner(owner, assoc_name, fk_col, type_col, type_val)
      rel._preload_association_records(rows) unless rows.nil?
      proxy = ActiveRecord::Associations::CollectionProxy.new(rows || [], rel, owner, assoc_name)
      if !owner.nil? && !rows.nil? && !assoc_name.nil?
        cache_ivar = :"@#{assoc_name}_cache"
        if owner.instance_variable_defined?(cache_ivar) && owner.instance_variable_get(cache_ivar).equal?(rows)
          owner.instance_variable_set(cache_ivar, proxy)
        end
      end
      proxy
    end

    def _attach_association_owner(owner, assoc_name, fk_col = nil, type_col = nil, type_val = nil)
      @__assoc_owner = owner
      @__assoc_name = assoc_name
      @__assoc_fk = fk_col
      @__assoc_type_col = type_col
      @__assoc_type_val = type_val
      self
    end

    def _preload_association_records(rows)
      @records = rows
      self
    end

    # Collection-proxy builders/creators with optional args, block, and `<<`.
    def build(conditions = {}, &block)
      attrs = scope_attributes.merge(conditions || {})
      if @__assoc_owner && @__assoc_name
        hold_method = :"__hold_#{@__assoc_name}"
        owner_unsaved = @__assoc_owner.respond_to?(:new_record?) && @__assoc_owner.new_record?
        if owner_unsaved && !@__assoc_owner.respond_to?(hold_method)
          raise NotImplementedError,
            "build through a detached association on unsaved #{@__assoc_owner.class}##{@__assoc_name} requires association holding"
        end
        if !owner_unsaved && @__assoc_fk && !attrs.key?(@__assoc_fk) && @__assoc_owner.respond_to?(:_primary_key_value)
          attrs[@__assoc_fk] = @__assoc_owner._primary_key_value
        end
        if @__assoc_type_col && !attrs.key?(@__assoc_type_col)
          attrs[@__assoc_type_col] = @__assoc_type_val
        end
        rec = @model.new(attrs)
        yield rec if block
        if @__assoc_owner.respond_to?(hold_method)
          @__assoc_owner.public_send(hold_method, rec)
        end
        if @records && !@records.any? { |r| r.equal?(rec) }
          @records = @records + [rec]
        end
        return rec
      end
      rec = @model.new(attrs)
      yield rec if block
      rec
    end
    alias_method :new, :build

    def create(conditions = {}, &block)
      rec = build(conditions, &block)
      begin
        rec.save
      ensure
        unload_records
      end
      rec
    end

    def create!(conditions = {}, &block)
      rec = build(conditions, &block)
      begin
        rec.save!
      ensure
        unload_records
      end
      rec
    end

    def <<(*records)
      flat = records.flatten
      begin
        if @__assoc_owner && @__assoc_name
          push_method = :"__push_#{@__assoc_name}"
          owner_unsaved = @__assoc_owner.respond_to?(:new_record?) && @__assoc_owner.new_record?
          if @__assoc_owner.respond_to?(push_method)
            flat.each { |rec| @__assoc_owner.public_send(push_method, rec) }
            return self
          elsif owner_unsaved
            raise NotImplementedError,
              "<< through a detached association on unsaved #{@__assoc_owner.class}##{@__assoc_name} requires association holding"
          end
        end
        attrs = scope_attributes
        flat.each do |rec|
          attrs.each do |k, v|
            setter = :"#{k}="
            if rec.respond_to?(setter)
              rec.public_send(setter, v)
            else
              rec[k] = v
            end
          end
          rec.save!
        end
      ensure
        unload_records
      end
      self
    end

    # Delegate model class methods/scopes under `scoping`, and remaining
    # Array/Enumerable methods (`uniq`, `compact`, `min_by`, `reverse`, etc.)
    # to the loaded records, matching Rails' `Relation::Delegation`.
    def method_missing(method, *args, **kwargs, &block)
      if @model.respond_to?(method)
        scoping do
          if kwargs.empty?
            @model.public_send(method, *args, &block)
          else
            @model.public_send(method, *args, **kwargs, &block)
          end
        end
      elsif [].respond_to?(method)
        if kwargs.empty?
          to_a.public_send(method, *args, &block)
        else
          to_a.public_send(method, *args, **kwargs, &block)
        end
      else
        super
      end
    end

    def respond_to_missing?(method, include_private = false)
      @model.respond_to?(method) || [].respond_to?(method) || super
    end

    # Dynamic association joins (`joins(:card)`, `joins(card: :column)`,
    # `left_outer_joins([:column, { card: :board }])`) when the receiver's
    # model was not statically visible to `lower::scope_chain` (for example,
    # a relation returned by a helper method). Resolves via `Model._join_tail`
    # when present and falls back to `reflect_on_association` + target class
    # metadata so nested Hashes and Arrays compose hop by hop.
    def joins_specs!(method, specs)
      raise ArgumentError, "The method .#{method}() must contain arguments." if specs.empty?
      kind = method == "joins" ? "INNER JOIN" : "LEFT OUTER JOIN"
      specs.each do |spec|
        if spec.is_a?(String)
          joins!(spec)
        else
          frags = rh_resolve_join_spec(@model, spec, kind)
          if frags
            frags.each { |frag| joins!(frag) }
          else
            joins!(spec)
          end
        end
      end
      self
    end

    # Quote-aware named-bind substitution for both Symbol and String keys,
    # skipping single- and double-quoted SQL literals (with doubled-quote
    # escapes) and `::` casts so `:name` inside SQL strings is never rewritten.
    def substitute_named_binds(sql, binds)
      out = +""
      i = 0
      n = sql.length
      while i < n
        ch = sql[i]
        if ch == "'" || ch == "\""
          quote = ch
          out << ch
          i += 1
          while i < n
            c = sql[i]
            out << c
            i += 1
            if c == quote
              if i < n && sql[i] == quote
                out << sql[i]
                i += 1
              else
                break
              end
            end
          end
        elsif ch == ":"
          if i + 1 < n && sql[i + 1] == ":"
            out << "::"
            i += 2
          elsif (i == 0 || sql[i - 1] != ":") && i + 1 < n && named_bind_start?(sql[i + 1])
            j = i + 1
            j += 1 while j < n && named_bind_char?(sql[j])
            name = sql[i + 1, j - i - 1]
            key_sym = name.to_sym
            if binds.key?(key_sym)
              out << ActiveRecord::Base._escape_sql_bind(binds[key_sym])
              i = j
            elsif binds.key?(name)
              out << ActiveRecord::Base._escape_sql_bind(binds[name])
              i = j
            else
              out << ch
              i += 1
            end
          else
            out << ch
            i += 1
          end
        else
          out << ch
          i += 1
        end
      end
      out
    end

    alias_method :rh_shared_find_by, :find_by

    def find_by(conditions = nil, *args, **kwargs)
      if conditions.is_a?(String) || conditions.is_a?(Array)
        return where(conditions, *args).limit(1).first
      end
      if conditions.nil? && !kwargs.empty?
        return where(kwargs).limit(1).first
      end
      if conditions.is_a?(Hash)
        conds = kwargs.empty? ? conditions : conditions.merge(kwargs)
        return where(conds).limit(1).first
      end
      rh_shared_find_by(conditions)
    end

    def find_by!(conditions = nil, *args, **kwargs)
      result = find_by(conditions, *args, **kwargs)
      raise RecordNotFound.new("Couldn't find #{@model.name}", @model.name, @model.primary_key) if result.nil?
      result
    end

    def first_or_initialize(attrs = nil, &block)
      found = first
      return found unless found.nil?
      merged = scope_attributes
      merged = merged.merge(attrs) if attrs.is_a?(Hash)
      rec = @model.new(merged)
      yield(rec) if block_given?
      rec
    end

    def extending(*modules, &block)
      rel = spawn
      modules.flatten.each { |m| rel.extend(m) }
      rel.extend(Module.new(&block)) if block_given?
      rel
    end

    # Rails' `Calculations#pluck`: support arbitrary `Arel::Nodes::Node`
    # expressions AND decode table-qualified column specs such as
    # `"columns.work"` or `"\"columns\".\"work\""` through the owning table's
    # model (`Column.decode_plucked(:work, raw)`) so SQLite boolean/temporal/JSON
    # columns from joined tables return typed Ruby values (`true`/`false`, etc.)
    # rather than raw `1`/`0` integers.
    QUALIFIED_COLUMN_RE = /\A[a-zA-Z_][a-zA-Z0-9_]*\.[a-zA-Z_][a-zA-Z0-9_]*\z/.freeze

    alias_method :rh_shared_pluck, :pluck

    def pluck(*cols)
      return [] if @null
      if cols.any? { |c| c.is_a?(Arel::Nodes::Node) && !c.is_a?(Arel::Nodes::SqlLiteral) }
        mapped = cols.map do |c|
          if c.is_a?(Arel::Nodes::Node) && !c.is_a?(Arel::Nodes::SqlLiteral)
            Arel::Nodes::SqlLiteral.new(c.respond_to?(:to_sql) ? c.to_sql : c.to_s)
          else
            c
          end
        end
        return pluck_sql(mapped)
      end
      return pluck_sql(cols) if cols.any? { |col| col.is_a?(Arel::Nodes::SqlLiteral) }
      columns = cols.length == 0 ? @model.schema_columns : cols
      projections = []
      columns.each_with_index do |col, index|
        projections << "#{pluck_column_sql(col)} AS v#{index}"
      end
      prior = @select_sql
      begin
        @select_sql = projections.join(", ")
        rows = ActiveRecord.adapter.select_rows(bound_sql)
      ensure
        @select_sql = prior
      end
      decoders = columns.map { |col| _cruby_pluck_decoder(col) }
      if columns.length == 1
        target_model, target_col = decoders[0]
        return rows.map { |row| _cruby_decode_plucked_value(target_model, target_col, row["v0"]) }
      end
      rows.map do |row|
        values = Array.new(columns.length)
        i = 0
        while i < columns.length
          target_model, target_col = decoders[i]
          values[i] = _cruby_decode_plucked_value(target_model, target_col, row["v#{i}"])
          i += 1
        end
        values
      end
    end

    private

    def resolve_belongs_to_conditions(condition)
      return condition unless condition.is_a?(Hash) && @model.respond_to?(:reflect_on_association)
      cols = @model.respond_to?(:schema_columns) ? @model.schema_columns : nil
      rewritten = nil
      condition.each do |k, v|
        ks = k.to_s
        if !v.is_a?(Hash) && !ks.include?(".") && !(cols && cols.include?(k.to_sym))
          refl = @model.reflect_on_association(k)
          if refl && refl.macro == :belongs_to
            unless rewritten
              rewritten = {}
              condition.each do |pk, pv|
                break if pk.equal?(k)
                rewritten[pk] = pv
              end
            end
            rewritten[refl.foreign_key.to_sym] = coerce_belongs_to_value(v)
            if refl.polymorphic?
              type_key = :"#{ks}_type"
              unless condition.key?(type_key) || condition.key?(type_key.to_s)
                if v.is_a?(ActiveRecord::Base)
                  rewritten[type_key] = v.class.respond_to?(:polymorphic_name) ? v.class.polymorphic_name : v.class.name
                elsif v.nil?
                  rewritten[type_key] = nil
                elsif v.is_a?(Array) && !v.empty? && v.all? { |x| x.is_a?(ActiveRecord::Base) }
                  types = v.map { |x| x.class.respond_to?(:polymorphic_name) ? x.class.polymorphic_name : x.class.name }.uniq
                  rewritten[type_key] = types.length == 1 ? types[0] : types
                end
              end
            end
            next
          end
        end
        rewritten[k] = v if rewritten
      end
      rewritten || condition
    end

    def coerce_belongs_to_value(val)
      if val.is_a?(ActiveRecord::Base)
        val._primary_key_value
      elsif val.is_a?(Array)
        val.map { |x| x.is_a?(ActiveRecord::Base) ? x._primary_key_value : x }
      else
        val
      end
    end

    def _cruby_pluck_decoder(col)
      if col.is_a?(String) && col.include?(".")
        cleaned = col.delete('"').delete("`").strip
        if QUALIFIED_COLUMN_RE.match?(cleaned)
          table, attr = cleaned.split(".", 2)
          attr_sym = attr.to_sym
          if table == @model.table_name.to_s
            return [@model, attr_sym]
          elsif ActiveRecord::Base.respond_to?(:_cruby_models_for_table)
            candidates = ActiveRecord::Base._cruby_models_for_table(table)
            target = candidates.find { |m| m.respond_to?(:schema_columns) && m.schema_columns.include?(attr_sym) } || candidates.first
            return [target, attr_sym] if target
          end
        end
      end
      [@model, col.respond_to?(:to_sym) ? col.to_sym : col]
    end

    def _cruby_column_type(target_model, table_name, attr_sym)
      if target_model.respond_to?(:schema_boolean_columns)
        return :boolean if target_model.schema_boolean_columns.include?(attr_sym)
        return :datetime if target_model.respond_to?(:schema_time_columns) && target_model.schema_time_columns.include?(attr_sym)
        return :date if target_model.respond_to?(:schema_date_columns) && target_model.schema_date_columns.include?(attr_sym)
        return :decimal if target_model.respond_to?(:schema_decimal_columns) && target_model.schema_decimal_columns.include?(attr_sym)
        return nil
      end
      return nil unless defined?(ActiveRecord::Connection) && ActiveRecord::Connection.respond_to?(:shared)
      t = table_name.to_s
      return nil if t.empty?
      cache = (Thread.current[:__rh_pluck_schema_types] ||= {})
      cols = cache[t]
      if cols.nil?
        prev_suppressed = Thread.current[:active_support_publishing_sql]
        Thread.current[:active_support_publishing_sql] = true
        begin
          raw_cols = ActiveRecord::Connection.shared.schema_cache.columns_hash(t)
          cols = {}
          raw_cols.each { |name, col_obj| cols[name.to_sym] = col_obj.type }
          cache[t] = cols unless cols.empty?
        rescue StandardError
          cols = {}
        ensure
          Thread.current[:active_support_publishing_sql] = prev_suppressed
        end
      end
      cols[attr_sym]
    end

    def _cruby_decode_plucked_value(target_model, attr_sym, raw)
      val = target_model.decode_plucked(attr_sym, raw)
      return nil if val.nil?
      return val unless attr_sym.is_a?(Symbol)
      table_name = target_model.respond_to?(:table_name) ? target_model.table_name : nil
      col_type = _cruby_column_type(target_model, table_name, attr_sym)
      case col_type
      when :boolean
        return val if val == true || val == false
        return val != 0 if val.is_a?(Integer)
        s = val.to_s.downcase
        return false if s == "0" || s == "f" || s == "false" || s.empty?
        true
      when :datetime
        val.is_a?(String) ? ActiveSupport.present_db(ActiveSupport.parse_db_time(val)) : val
      when :date
        if val.is_a?(String) && defined?(Date)
          begin
            Date.iso8601(val[0, 10])
          rescue ArgumentError
            val
          end
        else
          val
        end
      when :decimal
        defined?(BigDecimal) && !val.is_a?(BigDecimal) ? BigDecimal(val.to_s) : val
      else
        val
      end
    end

    def rh_resolve_join_spec(from_model, spec, kind)
      case spec
      when String
        [spec]
      when Symbol
        frags, _next = rh_resolve_single_join(from_model, spec, kind)
        frags
      when Array
        out = []
        spec.each do |item|
          part = rh_resolve_join_spec(from_model, item, kind)
          return nil if part.nil?
          out.concat(part)
        end
        out
      when Hash
        out = []
        spec.each do |assoc, nested|
          head, next_model = rh_resolve_single_join(from_model, assoc, kind)
          return nil if head.nil? || next_model.nil?
          out.concat(head)
          tail = rh_resolve_join_spec(next_model, nested, kind)
          return nil if tail.nil?
          out.concat(tail)
        end
        out
      end
    end

    def rh_resolve_single_join(from_model, assoc, kind)
      return [nil, nil] if from_model.nil?
      sym = assoc.to_sym
      target = from_model._association_target_class(sym)
      if from_model.respond_to?(:_join_tail)
        tail = from_model._join_tail(sym)
        unless tail.nil?
          rendered = kind == "INNER JOIN" ? "#{kind} #{tail}" : "#{kind} #{tail.gsub(" INNER JOIN ", " #{kind} ")}"
          return [[rendered], target]
        end
      end
      return [nil, nil] unless from_model._association_direct_joinable?(sym)
      refl = from_model.reflect_on_association(sym)
      return [nil, nil] if refl.nil? || refl.polymorphic? || target.nil?
      return [nil, nil] unless target.method(:_default_scope_where).owner == ActiveRecord::Base.singleton_class
      fk = refl.foreign_key
      return [nil, nil] if fk.nil? || fk.empty?
      adapter = ActiveRecord.adapter
      from_table = adapter.quote_column_name(from_model.table_name)
      to_table = adapter.quote_column_name(target.table_name)
      q_fk = adapter.quote_column_name(fk)
      frag = case refl.macro
             when :belongs_to
               q_pk = adapter.quote_column_name(target.primary_key)
               "#{kind} #{to_table} ON #{to_table}.#{q_pk} = #{from_table}.#{q_fk}"
             when :has_many, :has_one
               q_pk = adapter.quote_column_name(from_model.primary_key)
               "#{kind} #{to_table} ON #{to_table}.#{q_fk} = #{from_table}.#{q_pk}"
             else
               return [nil, nil]
             end
      [[frag], target]
    end
  end

  module Associations
    # CRuby reopen of `ActiveRecord::Associations::Preloader` adding support for
    # Rails' optional `scope:` Relation keyword (omitted from the shared
    # `preloading.rb` because Spinel cannot type a `scope: nil` default).
    class Preloader
      def initialize(records:, associations:, scope: nil)
        if !scope.nil? && !scope.is_a?(ActiveRecord::Relation)
          raise ArgumentError, "Preloader scope must be an ActiveRecord::Relation (got #{scope.class})"
        end
        @records = records
        @associations = associations
        @scope = scope
      end

      def call
        specs = @associations.is_a?(Array) ? @associations : [@associations]
        if @scope.nil?
          Preloading.records(@records, specs)
        else
          preload_scoped_records(@records, specs, @scope)
        end
        nil
      end

      private

      def preload_scoped_records(records, specs, scope)
        return nil if records.nil? || records.empty?
        records.group_by(&:class).each do |model, group|
          preload_scoped_group(model, group, specs, scope)
        end
        nil
      end

      def preload_scoped_group(model, group, specs, scope)
        specs.each do |spec|
          if spec.is_a?(Hash)
            spec.each { |name, nested| preload_scoped_assoc(model, group, name, nested, scope) }
          elsif spec.is_a?(Array)
            preload_scoped_group(model, group, spec, scope)
          elsif !spec.nil?
            preload_scoped_assoc(model, group, spec, nil, scope)
          end
        end
      end

      def preload_scoped_assoc(model, group, name, nested, scope)
        refl = model.respond_to?(:reflect_on_association) ? model.reflect_on_association(name) : nil
        return nil if refl.nil?
        loaded_m = :"#{name}_loaded?"
        setter_m = :"_preload_#{name}"
        target_m = :"#{name}_target"
        return nil unless group[0].respond_to?(loaded_m) && group[0].respond_to?(setter_m)

        out = []
        case refl.macro
        when :belongs_to
          fk = refl.foreign_key.to_sym
          ids = []
          group.each do |r|
            next if r.public_send(loaded_m)
            v = r[fk]
            ids << v unless v.nil? || v == 0
          end
          ids.uniq!
          by_id = {}
          if ids.any?
            pk = scope.model.primary_key.to_sym
            scope.where(pk => ids).to_a.each do |rec|
              by_id[rec._primary_key_value] = rec
            end
          end
          out = by_id.values
          group.each do |r|
            if r.public_send(loaded_m)
              held = r.public_send(name)
              out << held unless held.nil?
            else
              r.public_send(setter_m, by_id[r[fk]])
            end
          end
        when :has_many, :has_one
          if model.respond_to?(:"_preload_batch_#{name}")
            out = scope.scoping { model.public_send(:"_preload_batch_#{name}", group) } || []
          else
            # Scoped association without a raw batch loader (e.g. `has_many :active_cards, -> { ... }`):
            # merge the preloader scope onto the association's relation when it returns a Relation;
            # otherwise fall back to the batched FK query.
            unloaded_persisted = group.reject { |r| r.public_send(loaded_m) || r._primary_key_value.nil? }
            sample_rel = unloaded_persisted.empty? ? nil : unloaded_persisted[0].public_send(name)
            if sample_rel.is_a?(ActiveRecord::Relation)
              group.each do |r|
                if r.public_send(loaded_m)
                  if refl.macro == :has_many && r.respond_to?(target_m)
                    out.concat(r.public_send(target_m))
                  elsif refl.macro == :has_one
                    held = r.public_send(name)
                    out << held unless held.nil?
                  end
                elsif r._primary_key_value.nil?
                  r.public_send(setter_m, refl.macro == :has_many ? [] : nil)
                else
                  rel = r.equal?(unloaded_persisted[0]) ? sample_rel : r.public_send(name)
                  rows = rel.is_a?(ActiveRecord::Relation) ? rel.merge(scope).to_a : []
                  r.public_send(setter_m, refl.macro == :has_many ? rows : rows.first)
                  out.concat(rows)
                end
              end
            else
              out = preload_scoped_direct_children(group, refl, name, loaded_m, setter_m, target_m, scope)
            end
          end
        end

        preload_scoped_records(out, [nested], scope) if !nested.nil? && !out.empty?
        nil
      end

      def preload_scoped_direct_children(group, refl, name, loaded_m, setter_m, target_m, scope)
        fk = refl.foreign_key.to_sym
        ids = []
        group.each do |r|
          next if r.public_send(loaded_m)
          k = r._primary_key_value
          ids << k unless k.nil?
        end
        ids.uniq!
        fetched = ids.any? ? scope.where(fk => ids).to_a : []
        grouped = {}
        fetched.each do |rec|
          k = rec.respond_to?(fk) ? rec.public_send(fk) : rec[fk]
          (grouped[k] ||= []) << rec
        end
        out = fetched.dup
        group.each do |r|
          if r.public_send(loaded_m)
            if refl.macro == :has_many && r.respond_to?(target_m)
              out.concat(r.public_send(target_m))
            elsif refl.macro == :has_one
              held = r.public_send(name)
              out << held unless held.nil?
            end
          else
            list = grouped[r._primary_key_value] || []
            r.public_send(setter_m, refl.macro == :has_many ? list : list.first)
          end
        end
        out
      end
    end
  end

  module Reflection
    class AssociationReflection
      attr_writer :_target_class_name

      def klass
        cname = @_target_class_name
        return nil if cname.nil? || cname.empty?
        Object.const_get(cname)
      rescue NameError
        nil
      end
    end
  end

  class Base
    def self._association_class_name(name)
      needle = name.to_s
      names = _association_names
      cnames = _association_class_names
      i = 0
      while i < names.length
        return cnames[i].to_s if names[i].to_s == needle
        i += 1
      end
      ""
    end

    def self._association_direct_joinable?(name)
      needle = name.to_s
      names = _association_names
      flags = _association_direct_joinable
      i = 0
      while i < names.length
        return !!flags[i] if names[i].to_s == needle
        i += 1
      end
      false
    end

    def self._association_target_class(name)
      cname = _association_class_name(name)
      return nil if cname.empty?
      Object.const_get(cname)
    rescue NameError
      nil
    end

    class << self
      alias_method :rh_shared_reflect_on_association, :reflect_on_association

      def reflect_on_association(name)
        refl = rh_shared_reflect_on_association(name)
        return nil if refl.nil?
        refl._target_class_name = _association_class_name(name)
        refl
      end
    end
  end

  module Associations
    # Array-backed association proxy returned by CRuby direct `has_many`
    # readers. Inherits from `Array` so `is_a?(Array)`, `==`, `equal?`
    # identity on preloaded caches, and all Enumerable/Array operations run
    # directly over the folded/preloaded rows with zero extra SQL, while
    # Relation query chains, scopes, and association mutators (`build`,
    # `create`, `create!`, `<<`, `delete_all`, `destroy_all`) delegate to
    # the owner-bound `ActiveRecord::Relation`.
    class CollectionProxy < Array
      attr_reader :_assoc_owner, :_assoc_name, :_relation

      def initialize(rows, relation, owner, assoc_name)
        super(rows)
        @_relation = relation
        @_assoc_owner = owner
        @_assoc_name = assoc_name
      end

      def to_a
        Array.new(self)
      end

      def select(*specs, &block)
        return super(&block) if specs.empty? && block_given?
        @_relation.select(*specs)
      end

      def find(*args, &block)
        if args.empty?
          super(&block)
        elsif block && args.length == 1
          super(args[0], &block)
        elsif args.length == 1
          @_relation.find(args[0])
        else
          @_relation.find(args)
        end
      end

      def count(*args, &block)
        if args.empty? && !block
          @_relation.count
        elsif args.length == 1 && !block && (args[0].is_a?(Symbol) || args[0].is_a?(String))
          @_relation.count_of(args[0])
        else
          super(*args, &block)
        end
      end

      def sum(*args, &block)
        return super(&block) if block
        return super() if args.empty?
        return @_relation.sum(*args) if args.length == 1 && (args[0].is_a?(Symbol) || args[0].is_a?(String))
        super(*args)
      end

      def take(limit = nil)
        return self[0] if limit.nil?
        super(limit)
      end

      def as_json(options = nil)
        map { |rec| rec.as_json(options) }
      end

      def to_json(*args)
        map { |rec| rec.as_json }.to_json(*args)
      end

      def build(conditions = {}, &block)
        rec = @_relation.build(conditions, &block)
        Array.instance_method(:push).bind_call(self, rec) unless any? { |r| r.equal?(rec) }
        rec
      end
      alias_method :new, :build

      def create(conditions = {}, &block)
        begin
          rec = @_relation.create(conditions, &block)
        ensure
          _reset_owner_cache!
        end
        if rec.respond_to?(:persisted?) && rec.persisted? && !any? { |r| r.equal?(rec) }
          Array.instance_method(:push).bind_call(self, rec)
        end
        rec
      end

      def create!(conditions = {}, &block)
        begin
          rec = @_relation.create!(conditions, &block)
        ensure
          _reset_owner_cache!
        end
        Array.instance_method(:push).bind_call(self, rec) unless any? { |r| r.equal?(rec) }
        rec
      end

      def <<(*records)
        flat = records.flatten
        begin
          @_relation.<<(*flat)
        ensure
          _reset_owner_cache!
        end
        flat.each do |rec|
          Array.instance_method(:push).bind_call(self, rec) unless any? { |r| r.equal?(rec) }
        end
        self
      end

      def delete_all
        begin
          @_relation.delete_all
        ensure
          _reset_owner_cache!
          Array.instance_method(:clear).bind_call(self)
        end
      end

      def destroy_all
        begin
          @_relation.destroy_all
        ensure
          _reset_owner_cache!
          Array.instance_method(:clear).bind_call(self)
        end
      end

      def find_or_create_by(conditions = {}, &block)
        begin
          @_relation.find_or_create_by(conditions, &block)
        ensure
          _reset_owner_cache!
        end
      end

      def find_or_create_by!(conditions = {}, &block)
        begin
          @_relation.find_or_create_by!(conditions, &block)
        ensure
          _reset_owner_cache!
        end
      end

      def create_or_find_by(conditions = {}, &block)
        begin
          @_relation.create_or_find_by(conditions, &block)
        ensure
          _reset_owner_cache!
        end
      end

      def create_or_find_by!(conditions = {}, &block)
        begin
          @_relation.create_or_find_by!(conditions, &block)
        ensure
          _reset_owner_cache!
        end
      end

      def reload
        _reset_owner_cache!
        @_relation.unload_records
        Array.instance_method(:replace).bind_call(self, @_relation.to_a)
        self
      end

      def method_missing(method, *args, **kwargs, &block)
        if @_relation.respond_to?(method)
          if kwargs.empty?
            @_relation.public_send(method, *args, &block)
          else
            @_relation.public_send(method, *args, **kwargs, &block)
          end
        else
          super
        end
      end

      def respond_to_missing?(method, include_private = false)
        @_relation.respond_to?(method, include_private) || super
      end

      private

      def _reset_owner_cache!
        return if @_assoc_owner.nil? || @_assoc_name.nil?
        loaded_ivar = :"@#{@_assoc_name}_loaded"
        cache_ivar = :"@#{@_assoc_name}_cache"
        @_assoc_owner.instance_variable_set(loaded_ivar, false) if @_assoc_owner.instance_variable_defined?(loaded_ivar)
        @_assoc_owner.instance_variable_set(cache_ivar, nil) if @_assoc_owner.instance_variable_defined?(cache_ivar)
      end
    end
  end

  # Allow both compiled lambda-arg `after_commit(-> { ... })` and dynamic
  # block-form `connection.current_transaction.after_commit { ... }` on CRuby.
  class Connection
    def current_transaction
      ActiveRecord::Base.current_transaction
    end
  end

  class Transaction
    def after_commit(work = nil, &block)
      cb = work || block
      ActiveRecord::Base._after_commit(cb) unless cb.nil?
    end

    # Rails 7.2's `current_transaction.joinable?`.
    def joinable?
      depth = Db._txn_depth
      depth > 0 && ActiveRecord::Base._txn_parent_joinable?(depth)
    end
  end

  class Connection
    ForeignKeyDefinition = Struct.new(:from_table, :to_table, :column, :primary_key, :on_delete, :on_update) unless const_defined?(:ForeignKeyDefinition)

    def tables
      select_rows("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name").map { |row| row[0].to_s }
    end

    def open_transactions
      Db._txn_depth
    end

    def query_value(sql)
      select_value(sql)
    end

    def quote_table_name(name)
      "\"#{name.to_s.gsub('"', '""')}\""
    end

    def quote_column_name(name)
      "\"#{name.to_s.gsub('"', '""')}\""
    end

    def update(sql, name = nil, binds = [])
      exec_update(sql, name, binds)
    end

    def insert(sql, name = nil, _pk = nil, id_value = nil, _sequence_name = nil, binds = [])
      exec_update(sql, name, binds)
      id_value || select_value("SELECT last_insert_rowid()")
    end

    def foreign_keys(table)
      rows = select_rows("PRAGMA foreign_key_list(#{quote(table.to_s)})")
      rows.map do |row|
        on_del = normalize_fk_action(row[6])
        on_upd = normalize_fk_action(row[5])
        ForeignKeyDefinition.new(table.to_s, row[2].to_s, row[3].to_s, row[4].to_s, on_del, on_upd)
      end
    end

    def alter_table(_table_name, *_args, **_options)
      yield if block_given?
      nil
    end

    def add_reference(table, ref_name, type: :integer, foreign_key: false, index: true, null: true, polymorphic: false, **_options)
      if foreign_key && polymorphic
        raise ArgumentError, "Cannot add a foreign key on a polymorphic reference"
      end
      col_name = "#{ref_name}_id"
      sql_type = case type.to_sym
      when :string then "varchar"
      when :integer, :bigint then "integer"
      else type.to_s
      end
      sql = +"ALTER TABLE #{quote_table_name(table)} ADD COLUMN #{quote_column_name(col_name)} #{sql_type}"
      sql << " NOT NULL" if null == false
      if foreign_key
        fk_opts = foreign_key.is_a?(Hash) ? foreign_key : {}
        to_table = fk_opts[:to_table] || fk_opts["to_table"] || ActiveSupport::Inflector.pluralize(ref_name.to_s)
        pk = fk_opts[:primary_key] || fk_opts["primary_key"] || "id"
        on_delete = fk_action_sql(fk_opts[:on_delete] || fk_opts["on_delete"])
        on_update = fk_action_sql(fk_opts[:on_update] || fk_opts["on_update"])
        sql << " REFERENCES #{quote_table_name(to_table)} (#{quote_column_name(pk)})"
        sql << " ON DELETE #{on_delete}" if on_delete
        sql << " ON UPDATE #{on_update}" if on_update
        alter_table(table) {}
      end
      execute(sql)
      if polymorphic
        poly_sql = +"ALTER TABLE #{quote_table_name(table)} ADD COLUMN #{quote_column_name("#{ref_name}_type")} varchar"
        poly_sql << " NOT NULL" if null == false
        execute(poly_sql)
      end
      if index
        idx_cols = polymorphic ? ["#{ref_name}_type", col_name] : [col_name]
        idx_name = "index_#{table}_on_#{ref_name}"
        execute("CREATE INDEX IF NOT EXISTS #{quote_table_name(idx_name)} ON #{quote_table_name(table)} (#{idx_cols.map { |c| quote_column_name(c) }.join(", ")})")
      end
      nil
    end

    private

    def fk_action_sql(action)
      return nil if action.nil?
      case action.to_sym
      when :cascade then "CASCADE"
      when :nullify then "SET NULL"
      when :restrict then "RESTRICT"
      else raise ArgumentError, "Unsupported foreign key action: #{action.inspect}"
      end
    end

    def normalize_fk_action(action)
      case action.to_s.upcase
      when "CASCADE" then :cascade
      when "SET NULL" then :nullify
      when "RESTRICT" then :restrict
      else nil
      end
    end
  end

  class Base
    def self.find_each(start: nil, finish: nil, batch_size: 1000, error_on_ignore: nil, order: :asc, &block)
      all.find_each(start: start, finish: finish, batch_size: batch_size, error_on_ignore: error_on_ignore, order: order, &block)
    end
  end

  # Emit `instantiation.active_record` for explicit-`select` relations too
  # (the default `@select_sql.nil?` path fires via `_hydrate_all`). Uses
  # `prepend` rather than `alias_method` so other prepended wrappers on
  # `Relation#load_records` compose cleanly.
  module RelationInstantiationNotifications
    def load_records
      records = super
      if !@select_sql.nil? && records.is_a?(Array) && !records.empty? &&
         defined?(ActiveSupport::Notifications) &&
         ActiveSupport::Notifications.respond_to?(:listening?) &&
         ActiveSupport::Notifications.listening?("instantiation.active_record")
        ActiveSupport::Notifications.instrument(
          "instantiation.active_record",
          record_count: records.length,
          class_name: @model.name
        )
      end
      records
    end
  end
  Relation.prepend(RelationInstantiationNotifications)

  # Expand `where(assoc: record)` hashes on CRuby when `assoc` is not itself a
  # schema column, matching Rails' `PredicateBuilder` for polymorphic
  # (`<assoc>_type` + `<assoc>_id`, e.g. `Version.where(item: record)`) and
  # standard `<assoc>_id` associations.
  module RelationRecordHashConditions
    def hash_conditions(hash)
      if hash.is_a?(Hash) && @model.respond_to?(:schema_columns)
        cols = @model.schema_columns
        needs_expand = hash.any? do |k, v|
          !cols.include?(k.to_sym) && (v.is_a?(ActiveRecord::Base) || v.nil?) && cols.include?(:"#{k}_id")
        end
        if needs_expand
          merged = {}
          hash.each do |k, v|
            ksym = k.to_sym
            if !cols.include?(ksym) && (v.is_a?(ActiveRecord::Base) || v.nil?) && cols.include?(:"#{k}_id")
              merged[:"#{k}_type"] = v.nil? ? nil : v.class.base_class.name if cols.include?(:"#{k}_type")
              merged[:"#{k}_id"] = v.nil? ? nil : v._primary_key_value
            else
              merged[k] = v
            end
          end
          return super(merged)
        end
      end
      super
    end
  end
  Relation.prepend(RelationRecordHashConditions)

  # Rails' `ActiveRecord::Migration.suppress_messages` / `#suppress_messages`
  # (used by migration tests to silence DDL log output).
  class Migration
    def self.suppress_messages
      yield
    end

    def suppress_messages
      yield
    end
  end

  # Cache records loaded through an unrefined root `has_many` association
  # `Relation` onto its persisted owner (`owner._preload_<assoc>(rows)`), and
  # invalidate that cache on mutations (`unload_records`) or when a child
  # record is created referencing that owner (covering test-lowered
  # `owner.items.create!` -> `Item.create!(owner: owner)` rewrites). Derived/
  # filtered clones clear `@__assoc_root` in `initialize_copy` so `.where(...)`
  # / `.order(...)` queries never overwrite the owner's full association cache.
  module RelationAssociationRootCaching
    def _attach_association_owner(owner, assoc_name, fk_col = nil, type_col = nil, type_val = nil)
      super
      @__assoc_root = true
      self
    end

    def load_records
      rows = super
      if @__assoc_root && @__assoc_owner && @__assoc_name &&
         @limit.nil? && @offset.nil? &&
         !(@__assoc_owner.respond_to?(:new_record?) && @__assoc_owner.new_record?)
        preload_m = :"_preload_#{@__assoc_name}"
        if @__assoc_owner.respond_to?(preload_m)
          @__assoc_owner.public_send(preload_m, rows)
          auto = if @__assoc_owner.instance_variable_defined?(:@__rh_auto_cached_assocs)
            @__assoc_owner.instance_variable_get(:@__rh_auto_cached_assocs)
          end
          unless auto
            auto = {}
            @__assoc_owner.instance_variable_set(:@__rh_auto_cached_assocs, auto)
          end
          auto[@__assoc_name] = @model
        end
      end
      rows
    end

    def unload_records
      res = super
      if @__assoc_root && @__assoc_owner && @__assoc_name
        @__assoc_owner.instance_variable_set(:"@#{@__assoc_name}_loaded", false)
      end
      res
    end

    def update_all(*args, **kwargs)
      res = kwargs.empty? ? super(*args) : super(*args, **kwargs)
      if @__assoc_owner && @__assoc_name
        @__assoc_owner.instance_variable_set(:"@#{@__assoc_name}_loaded", false)
      end
      res
    end

    def delete_all(*args)
      res = super
      if @__assoc_owner && @__assoc_name
        @__assoc_owner.instance_variable_set(:"@#{@__assoc_name}_loaded", false)
      end
      res
    end

    def destroy_all(*args)
      res = super
      if @__assoc_owner && @__assoc_name
        @__assoc_owner.instance_variable_set(:"@#{@__assoc_name}_loaded", false)
      end
      res
    end

    def initialize_copy(other)
      super
      @__assoc_root = false
    end
  end
  Relation.prepend(RelationAssociationRootCaching)

  # When a `Relation` already holds loaded `@records` (for example after
  # `inverse_of` seating or preloading), `first_n(n)` slices the loaded rows
  # without hitting SQL or unloading `@records`, matching `last_n(n)` and
  # Rails' `Relation#first(n)`.
  module RelationFirstNLoaded
    def first_n(n)
      return @records.first(sql_limit(n)) unless @records.nil?
      super
    end
  end
  Relation.prepend(RelationFirstNLoaded)

  module AutoCachedAssocInvalidation
    def __track_saved_changes(was_new)
      res = super
      if was_new
        instance_variables.each do |iv|
          next unless iv.to_s.end_with?("_cache")
          owner = instance_variable_get(iv)
          next unless owner.is_a?(ActiveRecord::Base)
          next unless owner.instance_variable_defined?(:@__rh_auto_cached_assocs)
          auto = owner.instance_variable_get(:@__rh_auto_cached_assocs)
          next unless auto.is_a?(Hash) && !auto.empty?
          auto.each do |assoc_name, target_klass|
            if is_a?(target_klass)
              owner.instance_variable_set(:"@#{assoc_name}_loaded", false)
            end
          end
        end
      end
      res
    end
  end
  Base.prepend(AutoCachedAssocInvalidation)
end
