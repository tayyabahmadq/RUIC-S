#!/usr/bin/env python3
"""Companion budget derivation for Master Plan v1.1 (appendix 15.1).

Prints every intermediate value used by ruic::model and ruic::doctor so the
placement numbers can be independently verified.
"""

LAYERS_3B, KV_HEADS_3B, HEAD_DIM = 36, 2, 128
LAYERS_15B, KV_HEADS_15B = 28, 2
LAYERS_7B, KV_HEADS_7B = 28, 4

WEIGHTS_3B_MB = 1976
WEIGHTS_15B_MB = 1014
WEIGHTS_7B_MB = 4792
COMPUTE_MB = 307
USABLE_4GB_MB = 3482


def kv_per_token_mb(layers, kv_heads, bytes_per_element):
    return 2 * layers * kv_heads * HEAD_DIM * bytes_per_element / (1024 * 1024)


def kv_mb(layers, kv_heads, ctx, bytes_per_element):
    return kv_per_token_mb(layers, kv_heads, bytes_per_element) * ctx


def main():
    o_kv = kv_mb(LAYERS_3B, KV_HEADS_3B, 8192, 1)
    c_kv = kv_mb(LAYERS_15B, KV_HEADS_15B, 6144, 1)
    b_kv = kv_mb(LAYERS_7B, KV_HEADS_7B, 6144, 1)
    print(f"3B KV q8_0 @8192      = {o_kv:.0f} MB (f16 = {o_kv*2:.0f} MB)")
    print(f"1.5B KV q8_0 @6144    = {c_kv:.0f} MB (f16 = {c_kv*2:.0f} MB)")
    print(f"7B KV q8_0 @6144      = {b_kv:.0f} MB")
    planning = WEIGHTS_3B_MB + o_kv + COMPUTE_MB
    execution = WEIGHTS_15B_MB + c_kv + COMPUTE_MB
    escalation = 2 * WEIGHTS_15B_MB + 140 + COMPUTE_MB
    both = WEIGHTS_3B_MB + WEIGHTS_15B_MB + 228 + COMPUTE_MB
    tier_b = WEIGHTS_7B_MB + b_kv + COMPUTE_MB
    print(f"Planning peak         = {planning:.0f} MB / {USABLE_4GB_MB} -> {'OK' if planning <= USABLE_4GB_MB else 'REJECT'}")
    print(f"Execution peak        = {execution:.0f} MB / {USABLE_4GB_MB} -> {'OK' if execution <= USABLE_4GB_MB else 'REJECT'}")
    print(f"Escalation peak       = {escalation:.0f} MB / {USABLE_4GB_MB} -> {'OK' if escalation <= USABLE_4GB_MB else 'REJECT'}")
    print(f"Both resident         = {both:.0f} MB / {USABLE_4GB_MB} -> {'OK' if both <= USABLE_4GB_MB else 'REJECT'} (over by {both-USABLE_4GB_MB:.0f} MB)")
    print(f"Tier B @8GB           = {tier_b:.0f} MB / 6963 -> {'OK' if tier_b <= 6963 else 'REJECT'}")
    print(f"Coder context         = 4096 input + 2048 output = {4096+2048} == n_ctx 6144")


if __name__ == "__main__":
    main()
