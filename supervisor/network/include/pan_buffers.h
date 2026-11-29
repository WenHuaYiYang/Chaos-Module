#ifndef CHAOS_PAN_BUFFERS_H
#define CHAOS_PAN_BUFFERS_H

#include "pan_ethernet.h"

#define CHAOS_PAN_SDP_BYTES 1691u
#define CHAOS_PAN_HEAP_BYTES (24u * 1024u + 20u)

struct packet {
    unsigned length;
    uint8_t data[PAN_ETH_FRAME_MAX];
};

struct ring {
    unsigned head, count;
    struct packet packets[PAN_ETH_QUEUE_SIZE];
};

struct chaos_pan_buffers {
    struct ring rx, tx;
    struct packet rx_work, tx_work;
    uint8_t bnep_work[PAN_ETH_FRAME_MAX + 1];
    uint8_t sdp_packet[CHAOS_PAN_SDP_BYTES], sdp_incoming[CHAOS_PAN_SDP_BYTES];
    uint8_t flat[PAN_ETH_FRAME_MAX];
    _Alignas(4) uint8_t lwip_heap[CHAOS_PAN_HEAP_BYTES];
};

#ifdef CHAOS_PAN_PLUGIN
_Static_assert(sizeof(struct chaos_pan_buffers) == 58384, "PAN plugin workspace ABI");
struct chaos_pan_buffers *chaos_pan_buffers(void);
#endif

#endif
