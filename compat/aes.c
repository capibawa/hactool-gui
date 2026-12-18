#include "aes.h"

/* aes_mode_t's values, for the Rust implementation of aes.h (src/crypto.rs). */
const int hactool_aes_mode_ecb = AES_MODE_ECB;
const int hactool_aes_mode_ctr = AES_MODE_CTR;
const int hactool_aes_mode_xts = AES_MODE_XTS;
const int hactool_aes_mode_cbc = AES_MODE_CBC;
