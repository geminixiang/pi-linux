/* Build inside Alpine with openssl-dev. The very same ELF runs in the VM and
 * in pi-linux, using the same libcrypto binary and data. */
#define _POSIX_C_SOURCE 200809L
#include <openssl/evp.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

static uint8_t input[16384], encrypted[sizeof input + EVP_MAX_BLOCK_LENGTH];

static int sha256(unsigned blocks, uint8_t digest[32]) {
    EVP_MD_CTX *ctx = EVP_MD_CTX_new();
    int ok = ctx && EVP_DigestInit_ex(ctx, EVP_sha256(), NULL);
    for (unsigned i = 0; ok && i < blocks; i++)
        ok = EVP_DigestUpdate(ctx, input, sizeof input);
    unsigned n = 0;
    ok = ok && EVP_DigestFinal_ex(ctx, digest, &n) && n == 32;
    EVP_MD_CTX_free(ctx);
    return ok;
}

static int gcm(unsigned blocks, uint8_t tag[16]) {
    static const uint8_t key[16] = {1, 2, 3}, iv[12] = {4, 5, 6};
    EVP_CIPHER_CTX *ctx = EVP_CIPHER_CTX_new();
    int ok = ctx && EVP_EncryptInit_ex(ctx, EVP_aes_128_gcm(), NULL, key, iv);
    int n = 0;
    for (unsigned i = 0; ok && i < blocks; i++)
        ok = EVP_EncryptUpdate(ctx, encrypted, &n, input, sizeof input) && n == sizeof input;
    ok = ok && EVP_EncryptFinal_ex(ctx, encrypted, &n) && n == 0 &&
         EVP_CIPHER_CTX_ctrl(ctx, EVP_CTRL_GCM_GET_TAG, 16, tag);
    EVP_CIPHER_CTX_free(ctx);
    return ok;
}

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    int sha = strcmp(argv[1], "sha256") == 0;
    int aes = strcmp(argv[1], "aes-128-gcm") == 0;
    int hash = strcmp(argv[1], "hash-100m") == 0;
    if (!sha && !aes && !hash) return 2;
    for (unsigned i = 0; i < sizeof input; i++) input[i] = (uint8_t)(i * 17 + 3);
    // Warm dynamic resolution, dispatch and the same hot translated blocks.
    uint8_t output[32];
    if (!(aes ? gcm(1024, output) : sha256(1024, output))) return 1;
    struct timespec start, end;
    unsigned mib = hash ? 100 : aes ? 4096 : 2048;
    if (clock_gettime(CLOCK_MONOTONIC, &start) != 0) return 1;
    if (!(aes ? gcm(mib * 64, output) : sha256(mib * 64, output))) return 1;
    if (clock_gettime(CLOCK_MONOTONIC, &end) != 0) return 1;
    for (unsigned i = 0; i < (aes ? 16u : 32u); i++) printf("%02x", output[i]);
    putchar('\n');
    if (!hash) printf("%.9f\n", (double)(end.tv_sec - start.tv_sec) + (end.tv_nsec - start.tv_nsec) / 1e9);
    return 0;
}
