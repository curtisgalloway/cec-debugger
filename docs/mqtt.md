<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# Publishing CEC frames to MQTT

**Terms.** *MQTT*: a small publish/subscribe messaging protocol common in home
automation. *Broker*: the MQTT server that receives messages and passes them on.
*Topic*: the name a message is published under. *Frame*: one CEC message on the
wire. *Logical address*: the number a CEC device claims when it joins the bus.

The Pi can also publish every CEC frame it decodes to an MQTT broker, for
example to feed a home automation system. It is off until you give it a broker:
the image ships a service, `cec-tap-mqtt`, that starts at boot only if
`/etc/cec-tap/mqtt.env` exists. The image contains no broker name, user or
password.

## What is published

One JSON message per frame on `cec-tap/frames`, after the
same ringing filter as `watch`. No raw edges, no Home Assistant discovery
messages. For example, a playback device announcing its address:

```json
{"ack":true,"bytes":"4f:84:31:00:04","complete":true,"fields":{"phys-addr":"3.1.0.0","prim-devtype":"playback (0x04)"},"from":4,"from_name":"Playback Device 1","message":"REPORT_PHYSICAL_ADDR","opcode":"0x84","time":"2026-01-01T12:00:00.250Z","to":15,"to_name":"All"}
```

`time` is UTC. `from` and `to` are logical addresses (15 is broadcast). `ack` is
whether the last byte was acknowledged; for a broadcast it means nobody refused.
`message` is `POLL` for a one-byte frame and `null` for an opcode `cec-ctl` does
not know. `fields` holds what `cec-ctl` decoded, as strings. `complete` is false
for a frame that broke off before its last byte (bus glitches do that); it is
published with what was seen. `cec-tap/status` is `online` while the service
runs and `offline` (retained) after, including when the Pi loses power.

## Turn it on

Run this on the Pi. The block asks for the broker's hostname, a user
name, and a password that is typed without echo, writes
`/etc/cec-tap/mqtt.env` readable by root only, and starts the service, now and
at every boot. The parentheses make the shell read the whole block before it
asks, so pasting it works, and the answers vanish when it ends:

```bash
(
set -e
read -r -p "Broker hostname: " host
read -r -p "Broker user name: " user
read -rs -p "Broker password: " password; echo
umask 077
printf 'MQTT_HOST=%s\nMQTT_USERNAME=%s\nMQTT_PASSWORD=%s\n' "$host" "$user" "$password" > mqtt.env.new
sudo install -d -m 0755 /etc/cec-tap
sudo install -m 0600 -o root -g root mqtt.env.new /etc/cec-tap/mqtt.env
rm mqtt.env.new
sudo systemctl enable cec-tap-mqtt
sudo systemctl restart cec-tap-mqtt
)
```

## Settings

Give the Pi its own broker account that may publish only under `cec-tap/`. The
connection uses TLS on port 8883 and checks the broker's certificate against the
system's trusted authorities. For a plain broker on your own network, add
`MQTT_TLS=false` (port 1883). The file takes `KEY=VALUE` lines, no quotes or
shell expansion:

| Key | Default | |
| --- | --- | --- |
| `MQTT_HOST`, `MQTT_USERNAME`, `MQTT_PASSWORD` | none | Required |
| `MQTT_PORT` | 8883, or 1883 with `MQTT_TLS=false` | |
| `MQTT_TLS` | `true` | `true` or `false` |
| `MQTT_TOPIC` | `cec-tap` | Prefix for `/frames` and `/status` |

`cec-tap publish` refuses to start (exit status 3) if the file is missing or
readable by anyone but root. The password is never accepted on a command line
and never printed.

## Check it

On the Pi, `systemctl status cec-tap-mqtt` and
`journalctl -u cec-tap-mqtt`: the journal has connection changes and errors, and
never the frames. `systemctl is-enabled cec-tap-mqtt` prints `enabled` if it
will start at the next boot. From another machine,
`mosquitto_sub -h BROKER -t 'cec-tap/#' -v` with your broker's address and login.
If the broker goes away the Pi keeps capturing, drops the frames it cannot send,
and logs how many when it reconnects.

## Turn it off

```bash
sudo systemctl disable --now cec-tap-mqtt
sudo rm /etc/cec-tap/mqtt.env
```
