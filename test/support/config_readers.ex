defmodule Mjolnir.Test.ConfigReaders do
  @moduledoc """
  Finds Elixir code that parses the gateway's configuration language: the line of
  D1 of `remove-elixir-gateway-parser`. It reads source, so it can be shown code
  that must not come back.

  A *parse* derives a part from text: a split, a pattern, a search in a string, an
  address or number parser, or a binary pattern. It is found

    * with a table header or a key of the language in its pattern, wherever it is;
    * on a `backend` value, wherever it is;
    * on the content of a file, in the modules of the gateway, whatever the
      pattern.

  A value is followed through bindings, clauses, pipes, functions given to `Enum`
  and calls between the functions of the given sources. It is not followed
  through messages, structs or a function in a variable.
  """

  @string ~w(split splitter split_at starts_with? ends_with? contains? match? replace
             replace_prefix replace_suffix replace_leading replace_trailing slice at
             to_integer next_grapheme next_codepoint graphemes to_charlist)a
  @modules %{
    [:String] => @string,
    [:Regex] => ~w(run scan split replace match? named_captures)a,
    [:Integer] => ~w(parse)a,
    [:Float] => ~w(parse)a,
    [:URI] => ~w(parse new new!)a,
    [:Toml] => :all,
    :binary => ~w(split match matches part replace at first last bin_to_list)a,
    :re => ~w(run split replace)a,
    :string => :all,
    :inet => ~w(parse_address parse_strict_address parse_ipv4_address parse_ipv6_address
                parse_ipv4strict_address parse_ipv6strict_address)a
  }

  @keys "apex|subdomain|backend|node|suffix|fallthrough|wildcard|certificates|domains|" <>
          "require_tls|listen|listen_tls|cert|key|host|require_tls"
  # In a string or in a regular expression: `[[route]]`, `^\s*\[`, `apex =`, and
  # any interpolated key before an equals sign.
  @header ~r/\\?\[\\?\[\s*[a-z(]|\^(\\s\*)?\\\[(?!\^)|\\?\[(tls|acme|domain|route|alias|cert)\\?\]/
  @assignment ~r/(\b(#{@keys})\b|\x{0})["')\]]*(\\s[*+]?|\s)*=/u

  @doc """
  The parses in `sources`, a list of `{path, text}`, as `{path, function, what,
  text of the call}`. `gateway?` says of a path whether files are read there.
  """
  def find(sources, gateway?) do
    functions = Enum.flat_map(sources, &functions/1)
    params = settle(functions, gateway?, %{})

    functions
    |> Enum.flat_map(fn fun ->
      bound = bound(fun, gateway?, params)

      for(call <- calls(fun.body), what <- what(call, bound), do: hit(fun, what, call)) ++
        for {what, pattern} <- matched(fun, bound, params), do: hit(fun, what, pattern)
    end)
    |> Enum.uniq()
  end

  defp hit(fun, what, call), do: {fun.path, fun.name, what, Macro.to_string(call)}

  # ── The functions of a source, without pipes ───────────────────────────────

  defp functions({path, text}) do
    tree = text |> Code.string_to_quoted!() |> Macro.prewalk(&unpipe/1)

    {_, found} =
      Macro.prewalk(tree, [], fn
        {:defmodule, _, [{:__aliases__, _, names} | _]} = node, acc ->
          {node, [{:module, List.last(names)} | acc]}

        {kind, _, [head, body]} = node, acc when kind in [:def, :defp] and is_list(body) ->
          {name, args} = head |> unguarded() |> signature()
          fun = %{path: path, name: name, args: args, body: {:__block__, [], [head, body]}}
          {node, [fun | acc]}

        node, acc ->
          {node, acc}
      end)

    module = Enum.find_value(Enum.reverse(found), &(is_tuple(&1) && elem(&1, 1)))
    for %{} = fun <- found, do: Map.put(fun, :module, module)
  end

  defp unpipe({:|>, _, [left, {_, _, args} = right]}) when is_list(args),
    do: unpipe(Macro.pipe(unpipe(left), right, 0))

  defp unpipe(node), do: node

  defp unguarded({:when, _, [head, _]}), do: head
  defp unguarded(head), do: head

  defp signature({name, _, args}) when is_list(args), do: {name, args}
  defp signature({name, _, _}), do: {name, []}

  # ── Which names hold a backend, or the content of a file ───────────────────

  # Parameters that some call gives such a value: `{module, name, arity}` to
  # `{position, kind}`.
  defp settle(functions, gateway?, params) do
    more =
      for fun <- functions,
          bound = bound(fun, gateway?, params),
          {target, _, args} <- calls(fun.body),
          is_list(args),
          key = called(target, fun, length(args)),
          {arg, position} <- Enum.with_index(args),
          kind <- [:backend, :content],
          holds?(arg, kind, bound),
          reduce: params do
        acc ->
          Map.update(acc, key, MapSet.new([{position, kind}]), &MapSet.put(&1, {position, kind}))
      end

    if more == params, do: params, else: settle(functions, gateway?, more)
  end

  defp called(name, fun, arity) when is_atom(name), do: {fun.module, name, arity}

  defp called({:., _, [{:__aliases__, _, names}, name]}, _, arity),
    do: {List.last(names), name, arity}

  defp called(_, _, _), do: nil

  defp bound(fun, gateway?, params) do
    given =
      for {position, kind} <- Map.get(params, {fun.module, fun.name, length(fun.args)}, []),
          name <- names(Enum.at(fun.args, position)),
          do: {name, kind}

    start = %{vars: MapSet.new([{:backend, :backend} | given]), files?: gateway?.(fun.path)}
    spread(fun.body, start)
  end

  defp spread(body, bound) do
    more = %{bound | vars: MapSet.union(bound.vars, MapSet.new(bindings(body, bound)))}
    if more == bound, do: bound, else: spread(body, more)
  end

  defp bindings(body, bound) do
    {_, found} =
      Macro.prewalk(body, [], fn node, acc -> {node, binding(node, bound) ++ acc} end)

    found
  end

  # The variable at a field, and that of the typed row of an earlier binary.
  defp binding({key, {name, _, context}}, _)
       when key in ["backend", :backend, :untyped] and is_atom(name) and is_atom(context),
       do: [{name, :backend}]

  defp binding({op, _, [pattern, value]}, bound) when op in [:=, :<-],
    do: gives(value, [pattern], bound)

  defp binding({:case, _, [value, [{:do, clauses} | _]]}, bound) when is_list(clauses),
    do: gives(value, for({:->, _, [[pattern], _]} <- clauses, do: pattern), bound)

  # `Enum.map(value, fn part -> … end)`
  defp binding({_, _, args}, bound) when is_list(args) do
    patterns =
      for {:fn, _, clauses} <- args, {:->, _, [heads, _]} <- clauses, head <- heads, do: head

    if patterns == [], do: [], else: Enum.flat_map(args, &gives_plain(&1, patterns, bound))
  end

  defp binding(_, _), do: []

  defp gives_plain({:fn, _, _}, _, _), do: []
  defp gives_plain(value, patterns, bound), do: gives(value, patterns, bound)

  defp gives(value, patterns, bound) do
    for kind <- [:backend, :content],
        holds?(value, kind, bound),
        name <- Enum.flat_map(patterns, &names/1),
        do: {name, kind}
  end

  defp names({:when, _, [pattern, _]}), do: names(pattern)

  defp names(pattern) do
    {_, found} =
      Macro.prewalk(pattern, [], fn
        {:%{}, _, _}, acc ->
          {nil, acc}

        {name, _, context} = node, acc when is_atom(name) and is_atom(context) ->
          {node, [name | acc]}

        node, acc ->
          {node, acc}
      end)

    found -- [:_]
  end

  # Whether the expression has such a value in it. A map is not one because a field
  # of it is: its fields are reached by their names, and `backend` always is one.
  defp holds?(tree, kind, bound) do
    {_, found} =
      Macro.prewalk(tree, false, fn node, acc ->
        if source?(node, kind, bound), do: {nil, true}, else: {inner(node), acc}
      end)

    found
  end

  defp inner({:%{}, _, _}), do: nil

  defp inner({{:., _, [{name, _, context}, _]}, _, []}) when is_atom(name) and is_atom(context),
    do: nil

  defp inner({{:., _, [Access, :get]}, _, [_, _]}), do: nil
  defp inner(node), do: node

  defp source?({{:., _, [Access, :get]}, _, [_, key]}, :backend, _),
    do: key in ["backend", :backend]

  defp source?({{:., _, [_, :backend]}, _, _}, :backend, _), do: true

  defp source?({name, _, context}, kind, bound) when is_atom(name) and is_atom(context),
    do: MapSet.member?(bound.vars, {name, kind})

  defp source?("backend", :backend, _), do: true

  defp source?({:., _, [{:__aliases__, _, [:File]}, name]}, :content, %{files?: true}),
    do: name in ~w(read read! stream! open open!)a

  defp source?({:., _, [:file, name]}, :content, %{files?: true}),
    do: name in ~w(read_file consult)a

  defp source?({:read_generated, _, args}, :content, %{files?: true}) when is_list(args), do: true
  defp source?(_, _, _), do: false

  # ── The parses ─────────────────────────────────────────────────────────────

  defp calls(tree) do
    {_, found} =
      Macro.prewalk(tree, [], fn
        {_, _, args} = node, acc when is_list(args) -> {node, [node | acc]}
        node, acc -> {node, acc}
      end)

    found
  end

  defp what(call, bound) do
    if parse?(call) do
      for {what, true} <- [
            header: Enum.any?(texts(call), &(&1 =~ @header)),
            key: Enum.any?(texts(call), &(&1 =~ @assignment)),
            backend: holds?(call, :backend, bound),
            content: holds?(call, :content, bound)
          ],
          do: what
    else
      captured(call, bound)
    end
  end

  # A binary taken apart in a pattern: that of a field `backend`, whatever holds
  # it, and one that such a value or a file's content is matched with.
  defp matched(fun, bound, params) do
    given =
      for {position, kind} <- Map.get(params, {fun.module, fun.name, length(fun.args)}, []),
          do: {kind, Enum.at(fun.args, position)}

    {_, inside} =
      Macro.prewalk(fun.body, [], fn node, acc -> {node, positions(node, bound) ++ acc} end)

    positions = Enum.map(fun.args, &{:any, &1}) ++ given ++ inside

    for {kind, pattern} <- positions,
        {kind, part} <- if(kind == :any, do: fields(pattern), else: [{kind, pattern}]),
        taken_apart?(part),
        uniq: true,
        do: {kind, part}
  end

  # The patterns at a node, each with the kind of value it is matched with, or
  # `:any` for its own fields.
  defp positions({op, _, [pattern, value]}, bound) when op in [:=, :<-],
    do: matched_with([pattern], [value], bound)

  defp positions({:match?, _, [pattern, value]}, bound),
    do: matched_with([pattern], [value], bound)

  defp positions({:case, _, [value, [{:do, clauses} | _]]}, bound) when is_list(clauses),
    do: matched_with(heads(clauses), [value], bound)

  defp positions({:fn, _, clauses}, _), do: for(head <- heads(clauses), do: {:any, head})

  defp positions({_, _, args}, bound) when is_list(args) do
    heads = for {:fn, _, clauses} <- args, head <- heads(clauses), do: head
    matched_with(heads, Enum.reject(args, &match?({:fn, _, _}, &1)), bound)
  end

  # The clauses of `with … else`, `receive` and the like.
  defp positions({:->, _, [heads, _]}, _), do: for(head <- heads, do: {:any, head})
  defp positions(_, _), do: []

  defp heads(clauses), do: for({:->, _, [heads, _]} <- clauses, head <- heads, do: head)

  defp matched_with(patterns, values, bound) do
    kinds = for kind <- [:backend, :content], holds?(values, kind, bound), do: kind
    for pattern <- patterns, kind <- [:any | kinds], do: {kind, pattern}
  end

  defp fields(pattern) do
    {_, found} =
      Macro.prewalk(pattern, [], fn
        {key, value} = node, acc when key in ["backend", :backend, :untyped] ->
          {node, [{:backend, value} | acc]}

        node, acc ->
          {node, acc}
      end)

    found
  end

  # The fields of a map in the pattern are judged by their own keys.
  defp taken_apart?({:when, _, [pattern | _]}), do: taken_apart?(pattern)

  defp taken_apart?(pattern) do
    {_, found} =
      Macro.prewalk(pattern, false, fn
        {:%{}, _, _}, acc -> {nil, acc}
        {op, _, _}, _ when op in [:<>, :<<>>] -> {nil, true}
        node, acc -> {node, acc}
      end)

    found
  end

  # `Enum.map(value, &String.split(&1, ":"))`
  defp captured({_, _, args}, bound) do
    if Enum.any?(args, &(match?({:&, _, _}, &1) and Enum.any?(calls(&1), fn c -> parse?(c) end))) do
      for kind <- [:backend, :content], holds?(args, kind, bound), do: kind
    else
      []
    end
  end

  defp parse?({{:., _, [{:__aliases__, _, names}, name]}, _, _}), do: listed?(names, name)
  defp parse?({{:., _, [module, name]}, _, _}) when is_atom(module), do: listed?(module, name)
  defp parse?({:=~, _, _}), do: true
  # A capture such as `&String.split/2` has the name without arguments.
  defp parse?({:<>, _, [prefix, {name, _, context}]}) when is_binary(prefix) and is_atom(context),
    do: name in [:_, :backend] or prefix in ["unix:", "[", "[["]

  defp parse?(_), do: false

  defp listed?(module, name) do
    case @modules[module] do
      nil -> false
      :all -> true
      names -> name in names
    end
  end

  # The literals of a call. An interpolation is a NUL.
  defp texts({_, _, args}) do
    {_, found} =
      Macro.prewalk(args, [], fn
        {:<<>>, _, parts}, acc ->
          {nil, [Enum.map_join(parts, &if(is_binary(&1), do: &1, else: <<0>>)) | acc]}

        text, acc when is_binary(text) ->
          {text, [text | acc]}

        node, acc ->
          {node, acc}
      end)

    found
  end
end
