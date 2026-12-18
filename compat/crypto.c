#include "aes.h"
#include "sha.h"

/* aes.h and sha.h enum values, for their Rust implementations in src/crypto. */
const int hactool_aes_mode_ecb = AES_MODE_ECB;
const int hactool_aes_mode_ctr = AES_MODE_CTR;
const int hactool_aes_mode_xts = AES_MODE_XTS;
const int hactool_aes_mode_cbc = AES_MODE_CBC;
const int hactool_hash_type_sha256 = HASH_TYPE_SHA256;
