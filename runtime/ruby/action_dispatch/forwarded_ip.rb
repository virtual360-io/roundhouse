# frozen_string_literal: true

module ActionDispatch
  # Shared by the typed Request and the CRuby overlay. Parse untrusted
  # header values without raising, including on the Spinel request path.
  module ForwardedIp
    def self.hex_digit_value(ch, base)
      n = -1
      n = ch.ord - 48 if ch >= "0" && ch <= "9"
      if base == 16
        n = ch.ord - 87 if ch >= "a" && ch <= "f"
        n = ch.ord - 55 if ch >= "A" && ch <= "F"
      end
      return -1 if n < 0 || n >= base
      n
    end

    def self.parse_dec_octet(part)
      return -1 if part.length == 0 || part.length > 3
      return -1 if part.length > 1 && part.start_with?("0")
      value = 0
      i = 0
      while i < part.length
        d = hex_digit_value(part[i, 1].to_s, 10)
        return -1 if d < 0
        value = value * 10 + d
        i += 1
      end
      return -1 if value > 255
      value
    end

    def self.parse_v4_octets(text)
      parts = text.split(".", -1)
      return [] if parts.length != 4
      a = parse_dec_octet(parts[0].to_s)
      return [] if a < 0
      b = parse_dec_octet(parts[1].to_s)
      return [] if b < 0
      c = parse_dec_octet(parts[2].to_s)
      return [] if c < 0
      d = parse_dec_octet(parts[3].to_s)
      return [] if d < 0
      [a, b, c, d]
    end

    def self.parse_hex_group(group)
      return -1 if group.length == 0 || group.length > 4
      value = 0
      i = 0
      while i < group.length
        d = hex_digit_value(group[i, 1].to_s, 16)
        return -1 if d < 0
        value = value * 16 + d
        i += 1
      end
      value
    end

    def self.parse_v6_groups(part, allow_v4)
      out = []
      return out if part.length == 0
      groups = part.split(":", -1)
      i = 0
      while i < groups.length
        group = groups[i].to_s
        if group.include?(".")
          return [-1] if !allow_v4 || i != groups.length - 1
          v4 = parse_v4_octets(group)
          return [-1] if v4.length != 4
          out << v4[0]
          out << v4[1]
          out << v4[2]
          out << v4[3]
        else
          val = parse_hex_group(group)
          return [-1] if val < 0
          out << (val / 256)
          out << (val % 256)
        end
        i += 1
      end
      out
    end

    def self.parse_v6_octets(text)
      head = text
      tail = ""
      elided = false
      idx = text.index("::")
      unless idx.nil?
        elided = true
        head = text[0, idx].to_s
        tail = text[idx + 2, text.length - idx - 2].to_s
        return [] if tail.include?("::")
      end

      left = parse_v6_groups(head, !elided)
      return [] if left.length == 1 && left[0] < 0
      right = parse_v6_groups(tail, true)
      return [] if right.length == 1 && right[0] < 0

      fill = 16 - left.length - right.length
      if elided
        return [] if fill < 2
      else
        return [] if fill != 0
      end

      out = []
      i = 0
      while i < left.length
        out << left[i]
        i += 1
      end
      j = 0
      while j < fill
        out << 0
        j += 1
      end
      k = 0
      while k < right.length
        out << right[k]
        k += 1
      end
      out
    end

    def self.parse_ip_octets(text)
      return [] if text.length == 0
      return parse_v6_octets(text) if text.include?(":")
      parse_v4_octets(text)
    end

    def self.trusted_v4_octets?(a, b)
      return true if a == 169 && b == 254
      return true if a == 127
      return true if a == 10
      return true if a == 172 && (b & 0xf0) == 16
      a == 192 && b == 168
    end

    # Rails 8.1 RemoteIp trusts loopback, private and link-local ranges.
    # Also recognize mapped IPv4 peers on dual-stack listeners.
    def self.trusted_octets?(octets)
      if octets.length == 16
        return true if octets[0] == 0xfe && (octets[1] & 0xc0) == 0x80
        mapped = true
        i = 0
        while i < 10
          if octets[i] != 0
            mapped = false
            break
          end
          i += 1
        end
        if mapped && octets[10] == 0xff && octets[11] == 0xff
          return trusted_v4_octets?(octets[12], octets[13])
        end
        loopback = octets[15] == 1
        if loopback
          j = 0
          while j < 15
            if octets[j] != 0
              loopback = false
              break
            end
            j += 1
          end
          return true if loopback
        end
        return (octets[0] & 0xfe) == 0xfc
      end

      trusted_v4_octets?(octets[0], octets[1])
    end

    def self.trusted_peer?(value, for_host)
      peer = value.strip.downcase
      return true if peer == "localhost"
      octets = parse_ip_octets(peer)
      return false if octets.empty?
      # Roundhouse also accepts forwarded hosts from 100.64.0.0/10.
      # Keep that exception local to host selection.
      if for_host && octets.length == 4 && octets[0] == 100 && (octets[1] & 0xc0) == 64
        return true
      end
      trusted_octets?(octets)
    end

    # Accept plain addresses, IPv4:port and [IPv6]:port. Validate the
    # whole suffix before stripping it so garbage cannot become a hop.
    def self.strip_ip_port(token)
      t = token.strip
      if t.start_with?("[")
        return "" unless t.match?(/\A\[[0-9A-Fa-f:.]+\](:[0-9]{1,5})?\z/)
        close = t.index("]")
        return "" if close.nil?
        ip = t[1, close - 1].to_s
        return "" unless ip.include?(":")
        return "" if t[close + 2, t.length].to_s.to_i > 65535
        return ip
      end
      if t.count(":") == 1
        return "" unless t.match?(/\A[0-9.]+:[0-9]{1,5}\z/)
        colon = t.index(":")
        return "" if colon.nil?
        return "" if t[colon + 1, t.length].to_s.to_i > 65535
        return t[0, colon].to_s
      end
      t
    end

    # Walk from the trusted edge toward the client. Only valid addresses
    # may become the fallback when the entire chain is internal.
    def self.resolve(remote_addr, x_forwarded_for)
      peer = remote_addr.strip
      return peer if x_forwarded_for.empty? || !trusted_peer?(peer, false)

      candidates = x_forwarded_for.split(",")
      fallback = peer
      i = candidates.length - 1
      while i >= 0
        ip = strip_ip_port(candidates[i].to_s)
        octets = parse_ip_octets(ip)
        unless octets.empty?
          return ip unless trusted_octets?(octets)
          fallback = ip
        end
        i -= 1
      end
      fallback
    end
  end
end
