//! Exercise the CRuby Request overlay in an emitted project. The typed
//! Request has its own coverage in runtime/ruby/test/action_dispatch.
#[path = "support/emit_and_run.rs"]
mod emit_and_run;

#[test]
fn forwarded_client_and_host_use_the_socket_peer_in_the_ruby_overlay() {
    let run = emit_and_run::real_blog().run_ruby(
        r##"
[
  ["127.0.0.1", "198.51.100.7, unknown", "198.51.100.7", "public.test"],
  ["127.0.0.1", "unknown", "127.0.0.1", "public.test"],
  ["169.254.1.2", "198.51.100.7, fe80::1", "198.51.100.7", "public.test"],
  ["fe80::1", "198.51.100.7, 169.254.1.2", "198.51.100.7", "public.test"],
  ["100.64.0.1", "198.51.100.7", "100.64.0.1", "public.test"],
  ["192.0.2.1", "198.51.100.7", "192.0.2.1", "upstream.test"]
].each do |peer, chain, client, host|
  req = ActionDispatch::Request.new({
    "REMOTE_ADDR" => peer, "HTTP_X_FORWARDED_FOR" => chain,
    "HTTP_HOST" => "upstream.test", "HTTP_X_FORWARDED_HOST" => "public.test"
  })
  raise "wrong client for #{peer}: #{req.remote_ip}" unless req.remote_ip == client
  raise "wrong host for #{peer}: #{req.host}" unless req.host == host
end
puts "ALL OK"
"##,
    );
    run.assert_passes();
    assert!(run.stdout.contains("ALL OK"), "{}", run.stdout);
}
