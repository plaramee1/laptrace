//! Wire formats for WLED realtime UDP (#347): DDP, and WLED's own DRGB/DNRGB.
//!
//! DDP (http://www.3waylabs.com/ddp/, WLED listens on UDP 4048): a 10-byte
//! header, then RGB bytes.
//!
//! ```text
//! 0  flags     0x40 = version 1, | 0x01 = push (on the frame's last packet)
//! 1  sequence  1..=15 (low nibble), same for every packet of one frame
//! 2  type      0x0B = RGB, 8 bits per channel
//! 3  id        0x01 = the default output device
//! 4  offset    u32 big-endian, in BYTES into the frame
//! 8  length    u16 big-endian, data bytes in this packet
//! ```
//!
//! WLED takes at most 1440 data bytes (480 LEDs) per DDP packet, so a longer
//! frame goes out as several packets with rising offsets and push only on the
//! last; WLED shows the frame when the push packet arrives.
//!
//! WLED's UDP realtime (port 21324, "UDP Realtime" in WLED's sync settings):
//! DRGB = `[2, timeout_s, r, g, b, …]`, at most 490 LEDs from LED 0;
//! DNRGB = `[4, timeout_s, start_hi, start_lo, r, g, b, …]`, at most 489 LEDs
//! per packet from `start`. A frame that fits DRGB goes as one DRGB packet,
//! a longer one as DNRGB chunks. The timeout is how long WLED keeps the
//! realtime frame before going back to its own effect when packets stop.

pub type Rgb = [u8; 3];

pub const DDP_PORT: u16 = 4048;
pub const WLED_UDP_PORT: u16 = 21324;

pub const DDP_HEADER: usize = 10;
/// WLED's DDP_CHANNELS_PER_PACKET: 480 RGB LEDs.
pub const DDP_MAX_DATA: usize = 1440;
const DDP_VER1: u8 = 0x40;
const DDP_PUSH: u8 = 0x01;
const DDP_TYPE_RGB24: u8 = 0x0B;
const DDP_ID_DISPLAY: u8 = 0x01;

pub const DRGB_MAX_LEDS: usize = 490;
pub const DNRGB_MAX_LEDS: usize = 489;
const DRGB: u8 = 2;
const DNRGB: u8 = 4;

/// Seconds WLED keeps the last realtime frame once packets stop (then it
/// returns to its own state). Short, so a crashed laptrace does not leave a
/// flag lit.
pub const REALTIME_TIMEOUT_S: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Ddp,
    /// DRGB when the frame fits, else DNRGB.
    Drgb,
}

impl Protocol {
    pub fn default_port(self) -> u16 {
        match self {
            Protocol::Ddp => DDP_PORT,
            Protocol::Drgb => WLED_UDP_PORT,
        }
    }
}

/// One frame as DDP packets. `seq` is the frame counter; its nibble 1..=15 goes in byte 1.
pub fn ddp_packets(leds: &[Rgb], seq: u8) -> Vec<Vec<u8>> {
    let data: Vec<u8> = leds.iter().flatten().copied().collect();
    let seq = seq % 15 + 1;
    let mut out = Vec::new();
    let mut off = 0usize;
    loop {
        let n = (data.len() - off).min(DDP_MAX_DATA);
        let last = off + n >= data.len();
        let mut p = Vec::with_capacity(DDP_HEADER + n);
        p.push(DDP_VER1 | if last { DDP_PUSH } else { 0 });
        p.push(seq);
        p.push(DDP_TYPE_RGB24);
        p.push(DDP_ID_DISPLAY);
        p.extend_from_slice(&(off as u32).to_be_bytes());
        p.extend_from_slice(&(n as u16).to_be_bytes());
        p.extend_from_slice(&data[off..off + n]);
        out.push(p);
        off += n;
        if last {
            return out;
        }
    }
}

/// One frame as WLED UDP realtime packets: DRGB when it fits, else DNRGB chunks.
pub fn drgb_packets(leds: &[Rgb], timeout_s: u8) -> Vec<Vec<u8>> {
    if leds.len() <= DRGB_MAX_LEDS {
        let mut p = Vec::with_capacity(2 + leds.len() * 3);
        p.push(DRGB);
        p.push(timeout_s);
        p.extend(leds.iter().flatten());
        return vec![p];
    }
    leds.chunks(DNRGB_MAX_LEDS)
        .enumerate()
        .map(|(i, c)| {
            let start = (i * DNRGB_MAX_LEDS) as u16;
            let mut p = Vec::with_capacity(4 + c.len() * 3);
            p.push(DNRGB);
            p.push(timeout_s);
            p.extend_from_slice(&start.to_be_bytes());
            p.extend(c.iter().flatten());
            p
        })
        .collect()
}

pub fn packets(proto: Protocol, leds: &[Rgb], seq: u8) -> Vec<Vec<u8>> {
    match proto {
        Protocol::Ddp => ddp_packets(leds, seq),
        Protocol::Drgb => drgb_packets(leds, REALTIME_TIMEOUT_S),
    }
}

/// Decode DDP packets back into LEDs (for the fake receiver in tests): returns
/// the frame when a push packet completes it.
#[cfg(test)]
pub fn ddp_receive(buf: &mut Vec<u8>, p: &[u8]) -> Option<Vec<Rgb>> {
    assert!(p.len() >= DDP_HEADER, "short DDP packet");
    let off = u32::from_be_bytes([p[4], p[5], p[6], p[7]]) as usize;
    let len = u16::from_be_bytes([p[8], p[9]]) as usize;
    assert_eq!(p.len(), DDP_HEADER + len, "DDP length field");
    if buf.len() < off + len {
        buf.resize(off + len, 0);
    }
    buf[off..off + len].copy_from_slice(&p[DDP_HEADER..]);
    (p[0] & DDP_PUSH != 0).then(|| buf.chunks(3).map(|c| [c[0], c[1], c[2]]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leds(n: usize) -> Vec<Rgb> {
        (0..n).map(|i| [i as u8, (i >> 8) as u8, 7]).collect()
    }

    #[test]
    fn ddp_header_single_packet() {
        let f = leds(428);
        let ps = ddp_packets(&f, 0);
        assert_eq!(ps.len(), 1);
        let p = &ps[0];
        assert_eq!(p[0], 0x41, "version 1 + push");
        assert_eq!(p[1], 1, "sequence 1..15");
        assert_eq!(p[2], 0x0B, "RGB 8-bit");
        assert_eq!(p[3], 0x01, "display id");
        assert_eq!(&p[4..8], &[0, 0, 0, 0]);
        assert_eq!(u16::from_be_bytes([p[8], p[9]]), 428 * 3);
        assert_eq!(p.len(), 10 + 428 * 3);
        assert_eq!(&p[10..13], &[0, 0, 7]);
        assert_eq!(&p[13..16], &[1, 0, 7]);
    }

    #[test]
    fn ddp_splits_over_480_leds() {
        let f = leds(1000);
        let ps = ddp_packets(&f, 14);
        assert_eq!(ps.len(), 3, "480 + 480 + 40");
        let offs: Vec<u32> = ps.iter().map(|p| u32::from_be_bytes([p[4], p[5], p[6], p[7]])).collect();
        assert_eq!(offs, [0, 1440, 2880]);
        let lens: Vec<u16> = ps.iter().map(|p| u16::from_be_bytes([p[8], p[9]])).collect();
        assert_eq!(lens, [1440, 1440, 120]);
        assert_eq!(ps.iter().map(|p| p[0] & 1).collect::<Vec<_>>(), [0, 0, 1], "push only on the last");
        assert!(ps.iter().all(|p| p[1] == 15), "one sequence number per frame");
        let mut buf = Vec::new();
        assert_eq!(ddp_receive(&mut buf, &ps[0]), None);
        assert_eq!(ddp_receive(&mut buf, &ps[1]), None);
        assert_eq!(ddp_receive(&mut buf, &ps[2]).unwrap(), f);
    }

    #[test]
    fn ddp_exactly_480_is_one_packet() {
        assert_eq!(ddp_packets(&leds(480), 0).len(), 1);
        assert_eq!(ddp_packets(&leds(481), 0).len(), 2);
    }

    #[test]
    fn ddp_sequence_wraps_in_1_to_15() {
        for s in 0..=255u8 {
            let q = ddp_packets(&leds(1), s)[0][1];
            assert!((1..=15).contains(&q), "{s} -> {q}");
        }
    }

    #[test]
    fn drgb_when_it_fits() {
        let ps = drgb_packets(&leds(428), 2);
        assert_eq!(ps.len(), 1);
        assert_eq!(&ps[0][..2], &[2, 2]);
        assert_eq!(ps[0].len(), 2 + 428 * 3);
        assert_eq!(&ps[0][2 + 3 * 5..2 + 3 * 6], &[5, 0, 7]);
    }

    #[test]
    fn dnrgb_chunks_when_too_long() {
        let ps = drgb_packets(&leds(1000), 2);
        assert_eq!(ps.len(), 3, "489 + 489 + 22");
        for (i, p) in ps.iter().enumerate() {
            assert_eq!(p[0], 4);
            assert_eq!(p[1], 2);
            let start = u16::from_be_bytes([p[2], p[3]]) as usize;
            assert_eq!(start, i * 489);
            assert_eq!(&p[4..7], &[start as u8, (start >> 8) as u8, 7], "first LED of the chunk");
        }
        assert_eq!(ps[2].len(), 4 + 22 * 3);
    }
}
