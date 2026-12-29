# Postmortem: the hotspot that died during every scan

## Symptom

From a phone attached to `ESP32-RustOS`, tapping *scan* or *connect* in the
dashboard did three things at once: the hotspot seemed to disappear, the phone
dropped off the network, and the request never returned. The page had to be
reloaded after rejoining the AP, and the scan results were lost.

The UART log repeated this pattern on every attempt, roughly every two minutes
because the operator kept retrying:

```text
wifi:mode : sta + softAP
wifi: sta(GET) leave, AID = 1
wifi:mode : softAP
httpd_sock_err: error in send : 104
ESP_ERR_HTTPD_RESP_SEND
```

`error in send : 104` is `ECONNRESET`: the socket the HTTP server was writing to
had already been closed by the peer. `ESP_ERR_HTTPD_RESP_SEND` is the server's
own report of that failed send.

## What actually happened

The scanner and the connector both went through this sequence:

```
get_configuration()                     // ap
set_configuration(Mixed(client, ap))    // ap -> sta + softAP   <-- radio restarted
scan_n() / connect_client()
set_configuration(previous)             // sta + softAP -> ap   <-- radio restarted
```

`esp_wifi_set_mode()` is a restart point. Each call deauthenticates every station
on the softAP. The client that asked for the scan was one of those stations, and
its HTTP request was still open while the mode flip happened. The reply was
queued to a socket that no longer existed, so the browser got a network error
instead of JSON, and the operator had to rejoin the AP by hand.

The connect path was worse: on any error it called `restore_ap()`, which
disconnected the STA half, rebuilt the configuration as AP-only, and started the
radio again. A failed Wi-Fi password therefore also destroyed the hotspot.

## Fix

1. The driver is configured as `Configuration::Mixed(ClientConfiguration::default(), ap)`
   before the single `start()`. The mode is `sta + softAP` for the whole boot and
   is never set again.
2. `scan_json()` calls `scan_n::<16>()` on that live driver and does not touch the
   configuration at all.
3. `connect_begin()` replaces only the STA half, calls `connect()`, and returns
   `202` immediately. The outcome is observed by `/api/wifi/status`, which runs
   `tick()` to clear a successful attempt or to reset the STA half after 45 s.
   Nothing blocks the HTTP task for the duration of a connection attempt, and the
   reply leaves the device before the radio can move.
4. `revert_client()` (the error path) resets the STA half and leaves the AP half,
   its netif and its DHCP server untouched. `restore_ap()` is gone.

## Residual, physical limitation

An ESP32 has one radio. When the STA half associates on channel 6 while the
softAP is on channel 1, the softAP must follow to channel 6, which
deauthenticates its clients for a second or two. That is a hardware property, not
a bug in this firmware. The dashboard is written for it: the connect reply is
sent before the move, the polling tolerates failed fetches, and the tab resumes
by itself. If a deployment cannot tolerate the brief drop, do not join an
external network.

## Things deliberately **not** changed

- No longer timeouts, no retry loops, no "scan twice and hope": the cause was the
  mode switch, and retries only hid it.
- No fallback to AP-only mode on a failed connect: that fallback was itself a
  radio restart.
- The `RUSTOS_AP` netif key and the `192.168.4.1` DHCP router stay as they are;
  see [`ap-netif-duplicate-key.md`](ap-netif-duplicate-key.md).

## Verification

- Build: CI compiles the default and Phase 2 images (no board required).
- Host: `rustc --test src/protocol.rs` covers the pure logic; nothing that calls
  ESP-IDF is covered there.
- Hardware: the acceptance check is to scan, then connect, from a phone on the
  hotspot and confirm the request returns and the phone stays (or automatically
  rejoins). That check has **not** been run in this environment.
