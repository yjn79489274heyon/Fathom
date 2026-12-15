/*
 * Fathom C — penerjemah mandiri untuk bahasa Fathom (.fth)
 *
 * Satu berkas C, tanpa pustaka pihak ketiga, tanpa berkas host, tanpa skrip
 * host. Seluruh lexer, parser, mesin, REPL, dan server HTTP ditulis di sini.
 *
 * Bangun:
 *   cc -std=c11 -O2 -Wall -Wextra -Werror -pedantic -o 解释器/可执行/fathomc 解释器/C语言版/fathom.c
 *
 * Jalankan:
 *   ./解释器/可执行/fathomc                 REPL interaktif (klik dua kali di Finder)
 *   ./解释器/可执行/fathomc run BERKAS.fth
 *   ./解释器/可执行/fathomc eval '<sumber>'
 *   ./解释器/可执行/fathomc serve [port]
 *   ./解释器/可执行/fathomc --self-test
 */

#define _POSIX_C_SOURCE 200809L

#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <float.h>
#include <limits.h>
#include <locale.h>
#include <math.h>
#include <netinet/in.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>
#include <wchar.h>
#include <wctype.h>

#define FATHOM_VERSION "1.0"
#define LOOP_LIMIT 1000000ULL
#define CALL_DEPTH_LIMIT 256
#define PATH_STEP_LIMIT 100000ULL
#define PARSE_DEPTH_LIMIT 1024
#define STMT_DEPTH_LIMIT 4096
#define EVAL_DEPTH_LIMIT 8192
#define DEFAULT_PORT 8120

/* ------------------------------------------------------------------------- */
/* utilitas umum                                                             */
/* ------------------------------------------------------------------------- */

static void *xmalloc(size_t n) {
    void *p = malloc(n ? n : 1);
    if (!p) {
        fprintf(stderr, "Fathom: kehabisan memori\n");
        exit(1);
    }
    return p;
}

static void *xrealloc(void *p, size_t n) {
    void *q = realloc(p, n ? n : 1);
    if (!q) {
        fprintf(stderr, "Fathom: kehabisan memori\n");
        exit(1);
    }
    return q;
}

static char *xstrndup(const char *s, size_t n) {
    char *p = xmalloc(n + 1);
    if (n) memcpy(p, s, n);
    p[n] = '\0';
    return p;
}

static char *xstrdup(const char *s) { return xstrndup(s, strlen(s)); }

static int str_ieq(const char *a, const char *b) {
    while (*a && *b) {
        if (tolower((unsigned char)*a) != tolower((unsigned char)*b)) return 0;
        a++;
        b++;
    }
    return *a == '\0' && *b == '\0';
}

/* ------------------------------------------------------------------------- */
/* StrBuf: buffer byte yang dapat tumbuh                                     */
/* ------------------------------------------------------------------------- */

typedef struct {
    char *data;
    size_t len;
    size_t cap;
} StrBuf;

static void sb_init(StrBuf *b) {
    b->data = NULL;
    b->len = 0;
    b->cap = 0;
}

static void sb_free(StrBuf *b) {
    free(b->data);
    b->data = NULL;
    b->len = 0;
    b->cap = 0;
}

static void sb_reserve(StrBuf *b, size_t need) {
    if (need <= b->cap) return;
    size_t cap = b->cap ? b->cap : 64;
    while (cap < need) {
        if (cap > SIZE_MAX / 2) {
            cap = need;
            break;
        }
        cap *= 2;
    }
    b->data = xrealloc(b->data, cap);
    b->cap = cap;
}

static void sb_append(StrBuf *b, const char *s, size_t n) {
    if (n == 0) return;
    sb_reserve(b, b->len + n + 1);
    memcpy(b->data + b->len, s, n);
    b->len += n;
    b->data[b->len] = '\0';
}

static void sb_append_cstr(StrBuf *b, const char *s) { sb_append(b, s, strlen(s)); }

static void sb_append_char(StrBuf *b, char c) { sb_append(b, &c, 1); }

static void sb_appendf(StrBuf *b, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    va_list copy;
    va_copy(copy, ap);
    int n = vsnprintf(NULL, 0, fmt, copy);
    va_end(copy);
    if (n < 0) {
        va_end(ap);
        return;
    }
    sb_reserve(b, b->len + (size_t)n + 1);
    vsnprintf(b->data + b->len, (size_t)n + 1, fmt, ap);
    b->len += (size_t)n;
    va_end(ap);
}

/* Ambil isi buffer sebagai string malloc; buffer direset. */
static char *sb_take(StrBuf *b, size_t *out_len) {
    if (!b->data) {
        char *p = xmalloc(1);
        p[0] = '\0';
        if (out_len) *out_len = 0;
        return p;
    }
    if (b->len + 1 < b->cap) b->data[b->len] = '\0';
    char *p = b->data;
    if (out_len) *out_len = b->len;
    b->data = NULL;
    b->len = 0;
    b->cap = 0;
    return p;
}

static void sb_reset(StrBuf *b) {
    b->len = 0;
    if (b->data) b->data[0] = '\0';
}

/* ------------------------------------------------------------------------- */
/* Arena: alokasi bump untuk AST, string, dan nilai daur hidup program       */
/* ------------------------------------------------------------------------- */

typedef struct ArenaBlock {
    struct ArenaBlock *next;
    size_t used;
    size_t cap;
    unsigned char *data;
} ArenaBlock;

typedef struct {
    ArenaBlock *head;
    size_t block_size;
} Arena;

static void arena_init(Arena *a) {
    a->head = NULL;
    a->block_size = 64 * 1024;
}

static void *arena_alloc(Arena *a, size_t size) {
    const size_t align = 16;
    size = (size + align - 1) & ~(align - 1);
    if (size == 0) size = align;
    if (!a->head || a->head->cap - a->head->used < size) {
        size_t cap = a->block_size;
        if (cap < size) cap = size;
        ArenaBlock *blk = xmalloc(sizeof(ArenaBlock));
        blk->data = xmalloc(cap);
        blk->used = 0;
        blk->cap = cap;
        blk->next = a->head;
        a->head = blk;
    }
    void *p = a->head->data + a->head->used;
    a->head->used += size;
    return p;
}

static char *arena_strndup(Arena *a, const char *s, size_t n) {
    char *p = arena_alloc(a, n + 1);
    if (n) memcpy(p, s, n);
    p[n] = '\0';
    return p;
}

static void arena_free(Arena *a) {
    ArenaBlock *blk = a->head;
    while (blk) {
        ArenaBlock *next = blk->next;
        free(blk->data);
        free(blk);
        blk = next;
    }
    a->head = NULL;
}

/* ------------------------------------------------------------------------- */
/* UTF-8                                                                     */
/* ------------------------------------------------------------------------- */

/* Dekode satu titik kode. Mengembalikan panjang byte (1..4), atau 0 bila
 * rangkaian tidak sah. *idx diperbarui hanya bila berhasil. */
static int utf8_decode(const unsigned char *s, size_t len, size_t *idx, uint32_t *cp) {
    size_t i = *idx;
    if (i >= len) return 0;
    unsigned char c = s[i];
    uint32_t v;
    int n;
    if (c < 0x80) {
        *cp = c;
        *idx = i + 1;
        return 1;
    } else if ((c & 0xE0) == 0xC0) {
        n = 2;
        v = c & 0x1F;
    } else if ((c & 0xF0) == 0xE0) {
        n = 3;
        v = c & 0x0F;
    } else if ((c & 0xF8) == 0xF0) {
        n = 4;
        v = c & 0x07;
    } else {
        return 0;
    }
    if (i + (size_t)n > len) return 0;
    for (int k = 1; k < n; k++) {
        unsigned char cc = s[i + (size_t)k];
        if ((cc & 0xC0) != 0x80) return 0;
        v = (v << 6) | (uint32_t)(cc & 0x3F);
    }
    if (n == 2 && v < 0x80) return 0;
    if (n == 3 && v < 0x800) return 0;
    if (n == 4 && v < 0x10000) return 0;
    if (v > 0x10FFFF) return 0;
    if (v >= 0xD800 && v <= 0xDFFF) return 0;
    *cp = v;
    *idx = i + (size_t)n;
    return n;
}

static int utf8_valid(const char *s, size_t len) {
    size_t i = 0;
    while (i < len) {
        uint32_t cp;
        if (!utf8_decode((const unsigned char *)s, len, &i, &cp)) return 0;
    }
    return 1;
}

static size_t utf8_count(const char *s, size_t len) {
    size_t i = 0, count = 0;
    while (i < len) {
        uint32_t cp;
        if (!utf8_decode((const unsigned char *)s, len, &i, &cp)) {
            i++;
            count++;
        } else {
            count++;
        }
    }
    return count;
}

/* Salin titik kode ke-n (0-based). Mengembalikan 1 dan mengisi start/len. */
static int utf8_nth(const char *s, size_t len, size_t n, size_t *start, size_t *out_len) {
    size_t i = 0, k = 0;
    while (i < len) {
        size_t begin = i;
        uint32_t cp;
        int step = utf8_decode((const unsigned char *)s, len, &i, &cp);
        if (step == 0) {
            i = begin + 1;
        }
        if (k == n) {
            *start = begin;
            *out_len = i - begin;
            return 1;
        }
        k++;
    }
    return 0;
}

static int is_alpha_cp(uint32_t cp) {
    if (cp < 0x80) return isalpha((int)cp) != 0;
    return iswalpha((wint_t)cp) != 0;
}

static int is_alnum_cp(uint32_t cp) {
    if (cp < 0x80) return isalnum((int)cp) != 0;
    return iswalnum((wint_t)cp) != 0;
}

/* ------------------------------------------------------------------------- */
/* galat bahasa                                                              */
/* ------------------------------------------------------------------------- */

typedef struct {
    int line;
    char msg[2048];
} LangError;

static void err_set(LangError *e, int line, const char *fmt, ...) {
    e->line = line;
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(e->msg, sizeof(e->msg), fmt, ap);
    va_end(ap);
}

static void report_lang_error(const LangError *e) {
    fprintf(stderr, "Fathom error [line %d]: %s\n", e->line, e->msg);
}

/* ------------------------------------------------------------------------- */
/* nilai runtime                                                             */
/* ------------------------------------------------------------------------- */

typedef enum {
    VAL_NIL,
    VAL_BOOL,
    VAL_NUM,
    VAL_STR,
    VAL_LIST
} ValueType;

typedef struct Value Value;

struct Value {
    ValueType type;
    union {
        int boolean;
        double num;
        struct {
            const char *data;
            size_t len;
        } str;
        struct {
            const Value *items;
            size_t len;
        } list;
    } as;
};

static Value val_nil(void) {
    Value v;
    v.type = VAL_NIL;
    return v;
}

static Value val_bool(int b) {
    Value v;
    v.type = VAL_BOOL;
    v.as.boolean = b ? 1 : 0;
    return v;
}

static Value val_num(double n) {
    Value v;
    v.type = VAL_NUM;
    v.as.num = n;
    return v;
}

static Value val_str(const char *s, size_t len) {
    Value v;
    v.type = VAL_STR;
    v.as.str.data = s;
    v.as.str.len = len;
    return v;
}

static Value val_list(const Value *items, size_t len) {
    Value v;
    v.type = VAL_LIST;
    v.as.list.items = items;
    v.as.list.len = len;
    return v;
}

static int value_truthy(const Value *v) {
    switch (v->type) {
        case VAL_NIL: return 0;
        case VAL_BOOL: return v->as.boolean != 0;
        case VAL_NUM: return v->as.num != 0.0;
        case VAL_STR: return v->as.str.len != 0;
        case VAL_LIST: return v->as.list.len != 0;
    }
    return 0;
}

static const char *value_type_name(const Value *v) {
    switch (v->type) {
        case VAL_NIL: return "kosong";
        case VAL_BOOL: return "logika";
        case VAL_NUM: return "angka";
        case VAL_STR: return "teks";
        case VAL_LIST: return "daftar";
    }
    return "?";
}

static int values_equal(const Value *a, const Value *b) {
    if (a->type != b->type) return 0;
    switch (a->type) {
        case VAL_NIL: return 1;
        case VAL_BOOL: return a->as.boolean == b->as.boolean;
        case VAL_NUM: return a->as.num == b->as.num;
        case VAL_STR:
            return a->as.str.len == b->as.str.len &&
                   (a->as.str.len == 0 ||
                    memcmp(a->as.str.data, b->as.str.data, a->as.str.len) == 0);
        case VAL_LIST:
            if (a->as.list.len != b->as.list.len) return 0;
            for (size_t i = 0; i < a->as.list.len; i++) {
                if (!values_equal(&a->as.list.items[i], &b->as.list.items[i])) return 0;
            }
            return 1;
    }
    return 0;
}

/* Format angka f64: bilangan bulat tanpa ".0",
 * selain itu desimal terpendek yang bolak-balik tepat, tanpa notasi eksponen. */
static void expand_exponent(const char *s, char *out, size_t outsz) {
    const char *e = NULL;
    for (const char *p = s; *p; p++) {
        if (*p == 'e' || *p == 'E') {
            e = p;
            break;
        }
    }
    if (!e) {
        snprintf(out, outsz, "%s", s);
        return;
    }
    char mant[64];
    size_t mlen = (size_t)(e - s);
    if (mlen >= sizeof(mant)) mlen = sizeof(mant) - 1;
    memcpy(mant, s, mlen);
    mant[mlen] = '\0';
    int exp = atoi(e + 1);

    char sign[2] = {0, 0};
    char *digits = mant;
    if (digits[0] == '-') {
        sign[0] = '-';
        digits++;
    }
    char digitbuf[64];
    size_t nd = 0;
    int before = 0;
    int seen_dot = 0;
    for (char *p = digits; *p; p++) {
        if (*p == '.') {
            seen_dot = 1;
            continue;
        }
        if (*p < '0' || *p > '9') continue;
        if (nd + 1 < sizeof(digitbuf)) digitbuf[nd++] = *p;
        if (!seen_dot) before++;
    }
    digitbuf[nd] = '\0';
    int point = before + exp;

    StrBuf b;
    sb_init(&b);
    if (sign[0]) sb_append_char(&b, '-');
    if (point <= 0) {
        sb_append_cstr(&b, "0.");
        for (int i = 0; i < -point; i++) sb_append_char(&b, '0');
        sb_append(&b, digitbuf, nd);
    } else if ((size_t)point >= nd) {
        sb_append(&b, digitbuf, nd);
        for (size_t i = nd; i < (size_t)point; i++) sb_append_char(&b, '0');
    } else {
        sb_append(&b, digitbuf, (size_t)point);
        sb_append_char(&b, '.');
        sb_append(&b, digitbuf + point, nd - (size_t)point);
    }
    /* buang nol ekor setelah titik desimal */
    if (strchr(b.data, '.')) {
        while (b.len > 0 && b.data[b.len - 1] == '0') b.len--;
        if (b.len > 0 && b.data[b.len - 1] == '.') b.len--;
        b.data[b.len] = '\0';
    }
    snprintf(out, outsz, "%s", b.data ? b.data : "0");
    sb_free(&b);
}

static void fmt_num(double n, char *out, size_t outsz) {
    if (isnan(n)) {
        snprintf(out, outsz, "NaN");
        return;
    }
    if (isinf(n)) {
        snprintf(out, outsz, n < 0 ? "-inf" : "inf");
        return;
    }
    if (n == 0.0) {
        snprintf(out, outsz, "0");
        return;
    }
    if (fabs(n) < 1e15 && n == trunc(n)) {
        snprintf(out, outsz, "%lld", (long long)n);
        return;
    }
    char best[64];
    int found = 0;
    for (int p = 1; p <= 17; p++) {
        char buf[64];
        snprintf(buf, sizeof(buf), "%.*g", p, n);
        char *end = NULL;
        double back = strtod(buf, &end);
        if (end && *end == '\0' && back == n) {
            snprintf(best, sizeof(best), "%s", buf);
            found = 1;
            break;
        }
    }
    if (!found) snprintf(best, sizeof(best), "%.17g", n);
    expand_exponent(best, out, outsz);
}

static void value_display(const Value *v, StrBuf *out) {
    switch (v->type) {
        case VAL_NIL:
            sb_append_cstr(out, "kosong");
            break;
        case VAL_BOOL:
            sb_append_cstr(out, v->as.boolean ? "benar" : "salah");
            break;
        case VAL_NUM: {
            char buf[512];
            fmt_num(v->as.num, buf, sizeof(buf));
            sb_append_cstr(out, buf);
            break;
        }
        case VAL_STR:
            sb_append(out, v->as.str.data, v->as.str.len);
            break;
        case VAL_LIST:
            sb_append_char(out, '[');
            for (size_t i = 0; i < v->as.list.len; i++) {
                if (i > 0) sb_append_cstr(out, ", ");
                value_display(&v->as.list.items[i], out);
            }
            sb_append_char(out, ']');
            break;
    }
}

static char *value_to_string(Arena *a, const Value *v, size_t *out_len) {
    StrBuf b;
    sb_init(&b);
    value_display(v, &b);
    size_t len;
    char *raw = sb_take(&b, &len);
    char *copy = arena_strndup(a, raw, len);
    free(raw);
    if (out_len) *out_len = len;
    return copy;
}

/* ------------------------------------------------------------------------- */
/* lexer                                                                     */
/* ------------------------------------------------------------------------- */

typedef enum {
    TK_IDENT,
    TK_STR,
    TK_NUM,
    TK_SYM,
    TK_EOF
} TokKind;

typedef struct {
    TokKind kind;
    int line;
    const char *text; /* IDENT/STR: byte, NUL-terminated */
    size_t len;       /* IDENT/STR */
    double num;
    const char *sym;  /* SYM */
} Token;

typedef struct {
    Token *items;
    int len;
    int cap;
} TokenVec;

static void tv_push(TokenVec *v, Token t) {
    if (v->len == v->cap) {
        v->cap = v->cap ? v->cap * 2 : 32;
        v->items = xrealloc(v->items, (size_t)v->cap * sizeof(Token));
    }
    v->items[v->len++] = t;
}

static const char *two_char_sym(char a, char b) {
    if (a == '-' && b == '>') return "->";
    if (a == '=' && b == '=') return "==";
    if (a == '!' && b == '=') return "!=";
    if (a == '<' && b == '=') return "<=";
    if (a == '>' && b == '=') return ">=";
    if (a == '&' && b == '&') return "&&";
    if (a == '|' && b == '|') return "||";
    return NULL;
}

static const char *one_char_sym(char c) {
    switch (c) {
        case '{': return "{";
        case '}': return "}";
        case '(': return "(";
        case ')': return ")";
        case '[': return "[";
        case ']': return "]";
        case ',': return ",";
        case ';': return ";";
        case '+': return "+";
        case '-': return "-";
        case '*': return "*";
        case '/': return "/";
        case '%': return "%";
        case '!': return "!";
        case '<': return "<";
        case '>': return ">";
        case '=': return "=";
        default: return NULL;
    }
}

/* Lexer mengembalikan vektor token (malloc) atau 0 saat galat. */
static int lex_source(Arena *a, const char *src, size_t len, TokenVec *out, LangError *err) {
    memset(out, 0, sizeof(*out));
    if (!utf8_valid(src, len)) {
        err_set(err, 1, "sumber bukan UTF-8 yang valid");
        return 0;
    }
    size_t i = 0;
    int line = 1;
    while (i < len) {
        unsigned char c = (unsigned char)src[i];
        if (c == '\n') {
            line++;
            i++;
            continue;
        }
        if (c == ' ' || c == '\t' || c == '\r') {
            i++;
            continue;
        }
        if (c == '#' || (c == '/' && i + 1 < len && src[i + 1] == '/')) {
            while (i < len && src[i] != '\n') i++;
            continue;
        }
        {
            size_t probe = i;
            uint32_t cp = 0;
            int step = utf8_decode((const unsigned char *)src, len, &probe, &cp);
            if (step > 0 && (is_alpha_cp(cp) || cp == '_')) {
                size_t start = i;
                i = probe;
                while (i < len) {
                    size_t next = i;
                    uint32_t cp2 = 0;
                    int st = utf8_decode((const unsigned char *)src, len, &next, &cp2);
                    if (st == 0 || !(is_alnum_cp(cp2) || cp2 == '_')) break;
                    i = next;
                }
                Token t;
                t.kind = TK_IDENT;
                t.line = line;
                t.text = arena_strndup(a, src + start, i - start);
                t.len = i - start;
                t.num = 0;
                t.sym = NULL;
                tv_push(out, t);
                continue;
            }
        }
        if (c >= '0' && c <= '9') {
            size_t start = i;
            while (i < len && src[i] >= '0' && src[i] <= '9') i++;
            if (i + 1 < len && src[i] == '.' && src[i + 1] >= '0' && src[i + 1] <= '9') {
                i++;
                while (i < len && src[i] >= '0' && src[i] <= '9') i++;
            }
            char *text = xstrndup(src + start, i - start);
            char *end = NULL;
            errno = 0;
            double n = strtod(text, &end);
            if (!end || *end != '\0' || errno == ERANGE) {
                err_set(err, line, "angka tidak valid '%s'", text);
                free(text);
                free(out->items);
                memset(out, 0, sizeof(*out));
                return 0;
            }
            free(text);
            Token t;
            t.kind = TK_NUM;
            t.line = line;
            t.text = NULL;
            t.len = 0;
            t.num = n;
            t.sym = NULL;
            tv_push(out, t);
            continue;
        }
        if (c == '"') {
            int start_line = line;
            i++;
            StrBuf buf;
            sb_init(&buf);
            int closed = 0;
            while (i < len) {
                unsigned char ch = (unsigned char)src[i];
                if (ch == '"') {
                    closed = 1;
                    i++;
                    break;
                }
                if (ch == '\\') {
                    i++;
                    if (i >= len) break;
                    size_t esc_start = i;
                    uint32_t esc_cp = 0;
                    int esc_len = utf8_decode((const unsigned char *)src, len, &i, &esc_cp);
                    if (esc_len == 0) {
                        esc_cp = (unsigned char)src[esc_start];
                        i = esc_start + 1;
                    }
                    if (esc_cp == 'n') {
                        sb_append_char(&buf, '\n');
                    } else if (esc_cp == 't') {
                        sb_append_char(&buf, '\t');
                    } else if (esc_cp == 'r') {
                        sb_append_char(&buf, '\r');
                    } else if (esc_cp == '"') {
                        sb_append_char(&buf, '"');
                    } else if (esc_cp == '\\') {
                        sb_append_char(&buf, '\\');
                    } else if (esc_cp == '\n') {
                        line++;
                    } else {
                        sb_append(&buf, src + esc_start, (size_t)esc_len);
                    }
                    continue;
                }
                if (ch == '\n') line++;
                sb_append_char(&buf, (char)ch);
                i++;
            }
            if (!closed) {
                sb_free(&buf);
                err_set(err, start_line, "literal teks tidak ditutup");
                free(out->items);
                memset(out, 0, sizeof(*out));
                return 0;
            }
            size_t slen;
            char *raw = sb_take(&buf, &slen);
            Token t;
            t.kind = TK_STR;
            t.line = start_line;
            t.text = arena_strndup(a, raw, slen);
            t.len = slen;
            t.num = 0;
            t.sym = NULL;
            free(raw);
            tv_push(out, t);
            continue;
        }
        if (i + 1 < len) {
            const char *two = two_char_sym((char)c, src[i + 1]);
            if (two) {
                Token t;
                t.kind = TK_SYM;
                t.line = line;
                t.text = NULL;
                t.len = 0;
                t.num = 0;
                t.sym = two;
                tv_push(out, t);
                i += 2;
                continue;
            }
        }
        {
            const char *one = one_char_sym((char)c);
            if (one) {
                Token t;
                t.kind = TK_SYM;
                t.line = line;
                t.text = NULL;
                t.len = 0;
                t.num = 0;
                t.sym = one;
                tv_push(out, t);
                i++;
                continue;
            }
        }
        /* karakter tak terduga: tampilkan titik kode apa adanya */
        {
            size_t start = i;
            size_t probe = i;
            uint32_t cp = 0;
            int step = utf8_decode((const unsigned char *)src, len, &probe, &cp);
            if (step == 0) {
                probe = i + 1;
            }
            char show[8];
            size_t nshow = probe - start;
            if (nshow >= sizeof(show)) nshow = sizeof(show) - 1;
            memcpy(show, src + start, nshow);
            show[nshow] = '\0';
            err_set(err, line, "karakter tak terduga '%s'", show);
            free(out->items);
            memset(out, 0, sizeof(*out));
            return 0;
        }
    }
    Token eof;
    eof.kind = TK_EOF;
    eof.line = line;
    eof.text = NULL;
    eof.len = 0;
    eof.num = 0;
    eof.sym = NULL;
    tv_push(out, eof);
    return 1;
}

/* ------------------------------------------------------------------------- */
/* AST                                                                       */
/* ------------------------------------------------------------------------- */

typedef enum {
    BIN_ADD,
    BIN_SUB,
    BIN_MUL,
    BIN_DIV,
    BIN_MOD,
    BIN_EQ,
    BIN_NE,
    BIN_LT,
    BIN_LE,
    BIN_GT,
    BIN_GE,
    BIN_AND,
    BIN_OR
} BinOp;

typedef enum { UN_NEG, UN_NOT } UnOp;

typedef enum {
    EX_NUM,
    EX_STR,
    EX_BOOL,
    EX_NIL,
    EX_IDENT,
    EX_LIST,
    EX_UNARY,
    EX_BINARY,
    EX_CALL,
    EX_INDEX
} ExprKind;

typedef struct Expr Expr;

struct Expr {
    ExprKind kind;
    int line;
    union {
        double num;
        struct {
            const char *data;
            size_t len;
        } str;
        int boolean;
        const char *ident;
        struct {
            Expr **items;
            int len;
        } list;
        struct {
            int op;
            Expr *expr;
        } unary;
        struct {
            int op;
            Expr *left;
            Expr *right;
        } binary;
        struct {
            const char *name;
            Expr **args;
            int argc;
        } call;
        struct {
            Expr *base;
            Expr *index;
        } index;
    } as;
};

typedef struct Stmt Stmt;

typedef struct {
    Stmt **items;
    int len;
} Block;

typedef enum {
    ST_GRAPH,
    ST_FUNCTION,
    ST_IF,
    ST_WHILE,
    ST_ASSIGN,
    ST_RETURN,
    ST_EVAL,
    ST_WALK,
    ST_PATH,
    ST_LET,
    ST_PRINT
} StmtKind;

struct Stmt {
    StmtKind kind;
    int line;
    union {
        struct {
            const char *name;
            char **from;
            char **to;
            int edge_count;
        } graph;
        struct {
            const char *name;
            char **params;
            int param_count;
            Block body;
        } func;
        struct {
            Expr *cond;
            Block body;
            Block else_body;
        } ifs;
        struct {
            Expr *cond;
            Block body;
        } whiles;
        struct {
            const char *name;
            Expr *value;
        } binding; /* ST_LET / ST_ASSIGN */
        struct {
            int has_value;
            Expr *value;
        } ret;
        struct {
            Expr *expr;
        } eval;
        struct {
            const char *graph;
            Expr *from;
            Expr *depth;
            Expr *filter;
            Block body;
            Block else_body;
        } walk;
        struct {
            const char *graph;
            Expr *from;
            Expr *to;
            Block body;
        } path;
        struct {
            Expr *value;
        } print;
    } as;
};

typedef struct {
    Stmt **stmts;
    int len;
} Program;

/* ------------------------------------------------------------------------- */
/* parser                                                                    */
/* ------------------------------------------------------------------------- */

typedef struct {
    Token *toks;
    int count;
    int pos;
    Arena *arena;
    LangError *err;
    int failed;
    int depth;
    int stmt_depth;
} Parser;

static Token *p_peek(Parser *p) {
    if (p->pos >= p->count) return &p->toks[p->count - 1];
    return &p->toks[p->pos];
}

static int p_line(Parser *p) { return p_peek(p)->line; }

static Token *p_bump(Parser *p) {
    Token *t = p_peek(p);
    if (p->pos + 1 < p->count) p->pos++;
    return t;
}

static int p_at_eof(Parser *p) { return p_peek(p)->kind == TK_EOF; }

static int p_is_sym(Parser *p, const char *sym) {
    Token *t = p_peek(p);
    return t->kind == TK_SYM && strcmp(t->sym, sym) == 0;
}

static int p_eat_sym(Parser *p, const char *sym) {
    if (p_is_sym(p, sym)) {
        p_bump(p);
        return 1;
    }
    return 0;
}

static int p_is_kw(Parser *p, const char *kw) {
    Token *t = p_peek(p);
    return t->kind == TK_IDENT && strcmp(t->text, kw) == 0;
}

static int p_eat_kw(Parser *p, const char *kw) {
    if (p_is_kw(p, kw)) {
        p_bump(p);
        return 1;
    }
    return 0;
}

static void token_desc(Token *t, char *buf, size_t bufsz) {
    switch (t->kind) {
        case TK_IDENT:
            snprintf(buf, bufsz, "'%s'", t->text);
            break;
        case TK_STR:
            snprintf(buf, bufsz, "teks \"%s\"", t->text);
            break;
        case TK_NUM: {
            char nbuf[64];
            fmt_num(t->num, nbuf, sizeof(nbuf));
            snprintf(buf, bufsz, "angka %s", nbuf);
            break;
        }
        case TK_SYM:
            snprintf(buf, bufsz, "'%s'", t->sym);
            break;
        case TK_EOF:
            snprintf(buf, bufsz, "akhir masukan");
            break;
    }
}

static int p_fail(Parser *p, int line, const char *fmt, ...) {
    if (p->failed) return 0;
    p->failed = 1;
    p->err->line = line;
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(p->err->msg, sizeof(p->err->msg), fmt, ap);
    va_end(ap);
    return 0;
}

static int p_expect_sym(Parser *p, const char *sym) {
    if (p_eat_sym(p, sym)) return 1;
    char desc[1024];
    token_desc(p_peek(p), desc, sizeof(desc));
    return p_fail(p, p_line(p), "diharapkan '%s' tetapi ditemukan %s", sym, desc);
}

static int p_expect_kw(Parser *p, const char *kw) {
    if (p_eat_kw(p, kw)) return 1;
    char desc[1024];
    token_desc(p_peek(p), desc, sizeof(desc));
    return p_fail(p, p_line(p), "diharapkan '%s' tetapi ditemukan %s", kw, desc);
}

static const char *p_parse_name(Parser *p) {
    int line = p_line(p);
    Token *t = p_bump(p);
    if (t->kind == TK_IDENT || t->kind == TK_STR) return t->text;
    p_fail(p, line, "diharapkan sebuah nama");
    return NULL;
}

static const char *p_parse_node_name(Parser *p) {
    int line = p_line(p);
    Token *t = p_peek(p);
    if (t->kind == TK_IDENT || t->kind == TK_STR) {
        p_bump(p);
        return t->text;
    }
    if (t->kind == TK_NUM) {
        p_fail(p, line, "nama simpul harus berupa pengenal atau teks bertanda kutip");
        return NULL;
    }
    char desc[1024];
    token_desc(t, desc, sizeof(desc));
    p_fail(p, line, "diharapkan nama simpul tetapi ditemukan %s", desc);
    return NULL;
}

/* vektor pointer sementara */
typedef struct {
    void **items;
    int len;
    int cap;
} PtrVec;

static void pv_push(PtrVec *v, void *item) {
    if (v->len == v->cap) {
        v->cap = v->cap ? v->cap * 2 : 8;
        v->items = xrealloc(v->items, (size_t)v->cap * sizeof(void *));
    }
    v->items[v->len++] = item;
}

static void **pv_finish(Arena *a, PtrVec *v) {
    if (v->len == 0) {
        free(v->items);
        v->items = NULL;
        v->len = 0;
        v->cap = 0;
        return NULL;
    }
    void **out = arena_alloc(a, (size_t)v->len * sizeof(void *));
    memcpy(out, v->items, (size_t)v->len * sizeof(void *));
    free(v->items);
    v->items = NULL;
    v->len = 0;
    v->cap = 0;
    return out;
}

static Stmt *new_stmt(Parser *p, StmtKind kind, int line) {
    Stmt *s = arena_alloc(p->arena, sizeof(Stmt));
    memset(s, 0, sizeof(*s));
    s->kind = kind;
    s->line = line;
    return s;
}

static Expr *new_expr(Parser *p, ExprKind kind, int line) {
    Expr *e = arena_alloc(p->arena, sizeof(Expr));
    memset(e, 0, sizeof(*e));
    e->kind = kind;
    e->line = line;
    return e;
}

static Expr *p_parse_expr(Parser *p);
static Stmt *p_parse_stmt(Parser *p);

/* Parse blok; panjang disimpan sebelum vektor sementara dibebaskan. */
static int p_parse_block2(Parser *p, Block *out) {
    out->items = NULL;
    out->len = 0;
    if (!p_expect_sym(p, "{")) return 0;
    PtrVec stmts = {0};
    while (!p_is_sym(p, "}")) {
        if (p_at_eof(p)) {
            free(stmts.items);
            return p_fail(p, p_line(p), "blok tidak ditutup: diharapkan '}'");
        }
        Stmt *s = p_parse_stmt(p);
        if (!s) {
            free(stmts.items);
            return 0;
        }
        pv_push(&stmts, s);
        p_eat_sym(p, ";");
    }
    if (!p_expect_sym(p, "}")) {
        free(stmts.items);
        return 0;
    }
    for (int i = 0; i < stmts.len; i++) {
        Stmt *s = stmts.items[i];
        if (s->kind == ST_GRAPH) {
            free(stmts.items);
            return p_fail(p, s->line, "'graf' hanya boleh dideklarasikan di tingkat atas");
        }
        if (s->kind == ST_FUNCTION) {
            free(stmts.items);
            return p_fail(p, s->line, "'fungsi' hanya boleh dideklarasikan di tingkat atas");
        }
    }
    int n = stmts.len;
    out->items = (Stmt **)pv_finish(p->arena, &stmts);
    out->len = n;
    return 1;
}

static Stmt *p_parse_function(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "fungsi")) return NULL;
    Token *name_tok = p_bump(p);
    if (name_tok->kind != TK_IDENT) {
        p_fail(p, line, "diharapkan nama fungsi setelah 'fungsi'");
        return NULL;
    }
    if (!p_expect_sym(p, "(")) return NULL;
    PtrVec params = {0};
    if (!p_is_sym(p, ")")) {
        for (;;) {
            int param_line = p_line(p);
            Token *t = p_bump(p);
            if (t->kind != TK_IDENT) {
                free(params.items);
                p_fail(p, param_line, "diharapkan nama parameter fungsi");
                return NULL;
            }
            pv_push(&params, (void *)t->text);
            if (!p_eat_sym(p, ",")) break;
        }
    }
    if (!p_expect_sym(p, ")")) {
        free(params.items);
        return NULL;
    }
    Block body;
    if (!p_parse_block2(p, &body)) {
        free(params.items);
        return NULL;
    }
    int nparams = params.len;
    char **param_arr = (char **)pv_finish(p->arena, &params);
    Stmt *s = new_stmt(p, ST_FUNCTION, line);
    s->as.func.name = name_tok->text;
    s->as.func.params = param_arr;
    s->as.func.param_count = nparams;
    s->as.func.body = body;
    return s;
}

static Stmt *p_parse_if(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "jika")) return NULL;
    Expr *cond = p_parse_expr(p);
    if (!cond) return NULL;
    p_eat_kw(p, "maka");
    Block body;
    if (!p_parse_block2(p, &body)) return NULL;
    Block else_body;
    else_body.items = NULL;
    else_body.len = 0;
    if (p_eat_kw(p, "lain")) {
        if (p_is_kw(p, "jika")) {
            Stmt *nested = p_parse_if(p);
            if (!nested) return NULL;
            Stmt **one = arena_alloc(p->arena, sizeof(Stmt *));
            one[0] = nested;
            else_body.items = one;
            else_body.len = 1;
        } else {
            if (!p_parse_block2(p, &else_body)) return NULL;
        }
    }
    Stmt *s = new_stmt(p, ST_IF, line);
    s->as.ifs.cond = cond;
    s->as.ifs.body = body;
    s->as.ifs.else_body = else_body;
    return s;
}

static Stmt *p_parse_while(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "selama")) return NULL;
    Expr *cond = p_parse_expr(p);
    if (!cond) return NULL;
    Block body;
    if (!p_parse_block2(p, &body)) return NULL;
    Stmt *s = new_stmt(p, ST_WHILE, line);
    s->as.whiles.cond = cond;
    s->as.whiles.body = body;
    return s;
}

static Stmt *p_parse_assign(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "ubah")) return NULL;
    Token *name = p_bump(p);
    if (name->kind != TK_IDENT) {
        p_fail(p, line, "diharapkan nama variabel setelah 'ubah'");
        return NULL;
    }
    if (!p_expect_sym(p, "=")) return NULL;
    Expr *value = p_parse_expr(p);
    if (!value) return NULL;
    Stmt *s = new_stmt(p, ST_ASSIGN, line);
    s->as.binding.name = name->text;
    s->as.binding.value = value;
    return s;
}

static Stmt *p_parse_let(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "tetapkan")) return NULL;
    Token *name = p_bump(p);
    if (name->kind != TK_IDENT) {
        p_fail(p, line, "diharapkan nama variabel setelah 'tetapkan'");
        return NULL;
    }
    if (!p_expect_sym(p, "=")) return NULL;
    Expr *value = p_parse_expr(p);
    if (!value) return NULL;
    Stmt *s = new_stmt(p, ST_LET, line);
    s->as.binding.name = name->text;
    s->as.binding.value = value;
    return s;
}

static Stmt *p_parse_return(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "kembalikan")) return NULL;
    int has_value = 1;
    Expr *value = NULL;
    if (p_is_sym(p, "}") || p_is_sym(p, ";") || p_at_eof(p)) {
        has_value = 0;
    } else {
        value = p_parse_expr(p);
        if (!value) return NULL;
    }
    Stmt *s = new_stmt(p, ST_RETURN, line);
    s->as.ret.has_value = has_value;
    s->as.ret.value = value;
    return s;
}

static Stmt *p_parse_graph(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "graf")) return NULL;
    const char *name = p_parse_name(p);
    if (!name) return NULL;
    if (!p_expect_sym(p, "{")) return NULL;
    PtrVec froms = {0}, tos = {0};
    while (!p_is_sym(p, "}")) {
        if (p_at_eof(p)) {
            free(froms.items);
            free(tos.items);
            p_fail(p, p_line(p), "blok graf tidak ditutup: diharapkan '}'");
            return NULL;
        }
        const char *from = p_parse_node_name(p);
        if (!from) {
            free(froms.items);
            free(tos.items);
            return NULL;
        }
        if (!p_expect_sym(p, "->")) {
            free(froms.items);
            free(tos.items);
            return NULL;
        }
        const char *to = p_parse_node_name(p);
        if (!to) {
            free(froms.items);
            free(tos.items);
            return NULL;
        }
        pv_push(&froms, (void *)from);
        pv_push(&tos, (void *)to);
        p_eat_sym(p, ";");
    }
    if (!p_expect_sym(p, "}")) {
        free(froms.items);
        free(tos.items);
        return NULL;
    }
    int n = froms.len;
    char **farr = (char **)pv_finish(p->arena, &froms);
    char **tarr = (char **)pv_finish(p->arena, &tos);
    Stmt *s = new_stmt(p, ST_GRAPH, line);
    s->as.graph.name = name;
    s->as.graph.from = farr;
    s->as.graph.to = tarr;
    s->as.graph.edge_count = n;
    return s;
}

static Stmt *p_parse_walk(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "jelajahi")) return NULL;
    const char *graph = NULL;
    if (p_eat_kw(p, "dalam")) {
        graph = p_parse_name(p);
        if (!graph) return NULL;
    }
    if (!p_expect_kw(p, "dari")) return NULL;
    Expr *from = p_parse_expr(p);
    if (!from) return NULL;
    Expr *depth = NULL;
    if (p_eat_kw(p, "kedalaman")) {
        depth = p_parse_expr(p);
        if (!depth) return NULL;
    }
    Expr *filter = NULL;
    if (p_eat_kw(p, "jika")) {
        filter = p_parse_expr(p);
        if (!filter) return NULL;
    }
    if (filter) p_eat_kw(p, "maka");
    Block body;
    if (!p_parse_block2(p, &body)) return NULL;
    Block else_body;
    else_body.items = NULL;
    else_body.len = 0;
    if (filter && p_eat_kw(p, "lain")) {
        if (!p_parse_block2(p, &else_body)) return NULL;
    }
    Stmt *s = new_stmt(p, ST_WALK, line);
    s->as.walk.graph = graph;
    s->as.walk.from = from;
    s->as.walk.depth = depth;
    s->as.walk.filter = filter;
    s->as.walk.body = body;
    s->as.walk.else_body = else_body;
    return s;
}

static Stmt *p_parse_path(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "jalur")) return NULL;
    const char *graph = NULL;
    if (p_eat_kw(p, "dalam")) {
        graph = p_parse_name(p);
        if (!graph) return NULL;
    }
    if (!p_expect_kw(p, "dari")) return NULL;
    Expr *from = p_parse_expr(p);
    if (!from) return NULL;
    if (!p_expect_kw(p, "ke")) return NULL;
    Expr *to = p_parse_expr(p);
    if (!to) return NULL;
    Block body;
    if (!p_parse_block2(p, &body)) return NULL;
    Stmt *s = new_stmt(p, ST_PATH, line);
    s->as.path.graph = graph;
    s->as.path.from = from;
    s->as.path.to = to;
    s->as.path.body = body;
    return s;
}

static Stmt *p_parse_print(Parser *p) {
    int line = p_line(p);
    if (!p_expect_kw(p, "cetak")) return NULL;
    Expr *value = p_parse_expr(p);
    if (!value) return NULL;
    Stmt *s = new_stmt(p, ST_PRINT, line);
    s->as.print.value = value;
    return s;
}

static Stmt *p_parse_stmt_inner(Parser *p);

static Stmt *p_parse_stmt(Parser *p) {
    if (p->stmt_depth >= STMT_DEPTH_LIMIT) {
        p_fail(p, p_line(p), "blok bersarang terlalu dalam (maks %d)", STMT_DEPTH_LIMIT);
        return NULL;
    }
    p->stmt_depth++;
    Stmt *s = p_parse_stmt_inner(p);
    p->stmt_depth--;
    return s;
}

static Stmt *p_parse_stmt_inner(Parser *p) {
    int line = p_line(p);
    Token *t = p_peek(p);
    if (t->kind == TK_IDENT) {
        const char *w = t->text;
        if (strcmp(w, "graf") == 0) return p_parse_graph(p);
        if (strcmp(w, "fungsi") == 0) return p_parse_function(p);
        if (strcmp(w, "jika") == 0) return p_parse_if(p);
        if (strcmp(w, "selama") == 0) return p_parse_while(p);
        if (strcmp(w, "ubah") == 0) return p_parse_assign(p);
        if (strcmp(w, "kembalikan") == 0) return p_parse_return(p);
        if (strcmp(w, "jelajahi") == 0) return p_parse_walk(p);
        if (strcmp(w, "jalur") == 0) return p_parse_path(p);
        if (strcmp(w, "tetapkan") == 0) return p_parse_let(p);
        if (strcmp(w, "cetak") == 0) return p_parse_print(p);
        if (p->pos + 1 < p->count && p->toks[p->pos + 1].kind == TK_SYM &&
            strcmp(p->toks[p->pos + 1].sym, "(") == 0) {
            Expr *expr = p_parse_expr(p);
            if (!expr) return NULL;
            Stmt *s = new_stmt(p, ST_EVAL, line);
            s->as.eval.expr = expr;
            return s;
        }
        p_fail(p, line, "pernyataan tak dikenal '%s'", w);
        return NULL;
    }
    char desc[1024];
    token_desc(t, desc, sizeof(desc));
    p_fail(p, line, "diharapkan pernyataan tetapi ditemukan %s", desc);
    return NULL;
}

static Expr *p_parse_or(Parser *p);

static Expr *p_parse_primary(Parser *p) {
    int line = p_line(p);
    Token *t = p_bump(p);
    switch (t->kind) {
        case TK_NUM: {
            Expr *e = new_expr(p, EX_NUM, line);
            e->as.num = t->num;
            return e;
        }
        case TK_STR: {
            Expr *e = new_expr(p, EX_STR, line);
            e->as.str.data = t->text;
            e->as.str.len = t->len;
            return e;
        }
        case TK_IDENT: {
            if (strcmp(t->text, "benar") == 0) {
                Expr *e = new_expr(p, EX_BOOL, line);
                e->as.boolean = 1;
                return e;
            }
            if (strcmp(t->text, "salah") == 0) {
                Expr *e = new_expr(p, EX_BOOL, line);
                e->as.boolean = 0;
                return e;
            }
            if (strcmp(t->text, "kosong") == 0) {
                return new_expr(p, EX_NIL, line);
            }
            if (p_eat_sym(p, "(")) {
                PtrVec args = {0};
                if (!p_is_sym(p, ")")) {
                    for (;;) {
                        Expr *arg = p_parse_expr(p);
                        if (!arg) {
                            free(args.items);
                            return NULL;
                        }
                        pv_push(&args, arg);
                        if (!p_eat_sym(p, ",")) break;
                    }
                }
                if (!p_expect_sym(p, ")")) {
                    free(args.items);
                    return NULL;
                }
                int argc = args.len;
                Expr **arr = (Expr **)pv_finish(p->arena, &args);
                Expr *e = new_expr(p, EX_CALL, line);
                e->as.call.name = t->text;
                e->as.call.args = arr;
                e->as.call.argc = argc;
                return e;
            }
            Expr *e = new_expr(p, EX_IDENT, line);
            e->as.ident = t->text;
            return e;
        }
        case TK_SYM:
            if (strcmp(t->sym, "(") == 0) {
                Expr *inner = p_parse_expr(p);
                if (!inner) return NULL;
                if (!p_expect_sym(p, ")")) return NULL;
                return inner;
            }
            if (strcmp(t->sym, "[") == 0) {
                PtrVec items = {0};
                if (!p_is_sym(p, "]")) {
                    for (;;) {
                        Expr *item = p_parse_expr(p);
                        if (!item) {
                            free(items.items);
                            return NULL;
                        }
                        pv_push(&items, item);
                        if (!p_eat_sym(p, ",")) break;
                        if (p_is_sym(p, "]")) break;
                    }
                }
                if (!p_expect_sym(p, "]")) {
                    free(items.items);
                    return NULL;
                }
                int n = items.len;
                Expr **arr = (Expr **)pv_finish(p->arena, &items);
                Expr *e = new_expr(p, EX_LIST, line);
                e->as.list.items = arr;
                e->as.list.len = n;
                return e;
            }
            break;
        default:
            break;
    }
    {
        char desc[1024];
        token_desc(t, desc, sizeof(desc));
        p_fail(p, line, "diharapkan ekspresi tetapi ditemukan %s", desc);
        return NULL;
    }
}

static Expr *p_parse_postfix(Parser *p) {
    Expr *expr = p_parse_primary(p);
    if (!expr) return NULL;
    while (p_is_sym(p, "[")) {
        int line = p_line(p);
        p_bump(p);
        Expr *index = p_parse_expr(p);
        if (!index) return NULL;
        if (!p_expect_sym(p, "]")) return NULL;
        Expr *e = new_expr(p, EX_INDEX, line);
        e->as.index.base = expr;
        e->as.index.index = index;
        expr = e;
    }
    return expr;
}

static Expr *p_parse_unary_inner(Parser *p);

static Expr *p_parse_unary(Parser *p) {
    if (p->depth >= PARSE_DEPTH_LIMIT) {
        p_fail(p, p_line(p), "ekspresi terlalu dalam (maks %d)", PARSE_DEPTH_LIMIT);
        return NULL;
    }
    p->depth++;
    Expr *e = p_parse_unary_inner(p);
    p->depth--;
    return e;
}

static Expr *p_parse_unary_inner(Parser *p) {
    int line = p_line(p);
    if (p_eat_sym(p, "!")) {
        Expr *inner = p_parse_unary(p);
        if (!inner) return NULL;
        Expr *e = new_expr(p, EX_UNARY, line);
        e->as.unary.op = UN_NOT;
        e->as.unary.expr = inner;
        return e;
    }
    if (p_eat_sym(p, "-")) {
        Expr *inner = p_parse_unary(p);
        if (!inner) return NULL;
        Expr *e = new_expr(p, EX_UNARY, line);
        e->as.unary.op = UN_NEG;
        e->as.unary.expr = inner;
        return e;
    }
    return p_parse_postfix(p);
}

static Expr *make_binary(Parser *p, int op, Expr *left, Expr *right, int line) {
    Expr *e = new_expr(p, EX_BINARY, line);
    e->as.binary.op = op;
    e->as.binary.left = left;
    e->as.binary.right = right;
    return e;
}

static Expr *p_parse_multiplicative(Parser *p) {
    Expr *left = p_parse_unary(p);
    if (!left) return NULL;
    for (;;) {
        int op;
        if (p_is_sym(p, "*")) op = BIN_MUL;
        else if (p_is_sym(p, "/")) op = BIN_DIV;
        else if (p_is_sym(p, "%")) op = BIN_MOD;
        else break;
        int line = p_line(p);
        p_bump(p);
        Expr *right = p_parse_unary(p);
        if (!right) return NULL;
        left = make_binary(p, op, left, right, line);
    }
    return left;
}

static Expr *p_parse_additive(Parser *p) {
    Expr *left = p_parse_multiplicative(p);
    if (!left) return NULL;
    for (;;) {
        int op;
        if (p_is_sym(p, "+")) op = BIN_ADD;
        else if (p_is_sym(p, "-")) op = BIN_SUB;
        else break;
        int line = p_line(p);
        p_bump(p);
        Expr *right = p_parse_multiplicative(p);
        if (!right) return NULL;
        left = make_binary(p, op, left, right, line);
    }
    return left;
}

static Expr *p_parse_comparison(Parser *p) {
    Expr *left = p_parse_additive(p);
    if (!left) return NULL;
    for (;;) {
        int op;
        if (p_is_sym(p, "<")) op = BIN_LT;
        else if (p_is_sym(p, "<=")) op = BIN_LE;
        else if (p_is_sym(p, ">")) op = BIN_GT;
        else if (p_is_sym(p, ">=")) op = BIN_GE;
        else break;
        int line = p_line(p);
        p_bump(p);
        Expr *right = p_parse_additive(p);
        if (!right) return NULL;
        left = make_binary(p, op, left, right, line);
    }
    return left;
}

static Expr *p_parse_equality(Parser *p) {
    Expr *left = p_parse_comparison(p);
    if (!left) return NULL;
    for (;;) {
        int op;
        if (p_is_sym(p, "==")) op = BIN_EQ;
        else if (p_is_sym(p, "!=")) op = BIN_NE;
        else break;
        int line = p_line(p);
        p_bump(p);
        Expr *right = p_parse_comparison(p);
        if (!right) return NULL;
        left = make_binary(p, op, left, right, line);
    }
    return left;
}

static Expr *p_parse_and(Parser *p) {
    Expr *left = p_parse_equality(p);
    if (!left) return NULL;
    while (p_is_sym(p, "&&")) {
        int line = p_line(p);
        p_bump(p);
        Expr *right = p_parse_equality(p);
        if (!right) return NULL;
        left = make_binary(p, BIN_AND, left, right, line);
    }
    return left;
}

static Expr *p_parse_or(Parser *p) {
    Expr *left = p_parse_and(p);
    if (!left) return NULL;
    while (p_is_sym(p, "||")) {
        int line = p_line(p);
        p_bump(p);
        Expr *right = p_parse_and(p);
        if (!right) return NULL;
        left = make_binary(p, BIN_OR, left, right, line);
    }
    return left;
}

static Expr *p_parse_expr(Parser *p) { return p_parse_or(p); }

static int parse_program(Arena *a, const char *src, size_t len, Program *out, LangError *err) {
    TokenVec toks;
    if (!lex_source(a, src, len, &toks, err)) return 0;
    Parser p;
    p.toks = toks.items;
    p.count = toks.len;
    p.pos = 0;
    p.arena = a;
    p.err = err;
    p.failed = 0;
    p.depth = 0;
    p.stmt_depth = 0;

    PtrVec stmts = {0};
    for (;;) {
        while (p_eat_sym(&p, ";")) {
        }
        if (p_at_eof(&p)) break;
        Stmt *s = p_parse_stmt(&p);
        if (!s) {
            free(stmts.items);
            free(toks.items);
            return 0;
        }
        pv_push(&stmts, s);
    }
    int n = stmts.len;
    out->stmts = (Stmt **)pv_finish(a, &stmts);
    out->len = n;
    free(toks.items);
    return 1;
}

/* ------------------------------------------------------------------------- */
/* scope: bingkai lokal + global                                             */
/* ------------------------------------------------------------------------- */

typedef struct {
    const char *name;
    Value value;
} Binding;

typedef struct {
    Binding *items;
    int len;
    int cap;
} Frame;

typedef struct {
    Frame *frames;
    int frame_count;
    int frame_cap;
    Binding *globals;
    int global_len;
    int global_cap;
} Scope;

static void bindings_set(Binding **items, int *len, int *cap, const char *name, Value value) {
    for (int i = 0; i < *len; i++) {
        if (strcmp((*items)[i].name, name) == 0) {
            (*items)[i].value = value;
            return;
        }
    }
    if (*len == *cap) {
        *cap = *cap ? *cap * 2 : 8;
        *items = xrealloc(*items, (size_t)*cap * sizeof(Binding));
    }
    (*items)[*len].name = name;
    (*items)[*len].value = value;
    (*len)++;
}

static void scope_init(Scope *s) {
    memset(s, 0, sizeof(*s));
}

static void frame_push(Scope *s) {
    if (s->frame_count == s->frame_cap) {
        s->frame_cap = s->frame_cap ? s->frame_cap * 2 : 4;
        s->frames = xrealloc(s->frames, (size_t)s->frame_cap * sizeof(Frame));
    }
    Frame *f = &s->frames[s->frame_count++];
    memset(f, 0, sizeof(*f));
}

static void frame_pop(Scope *s) {
    if (s->frame_count == 0) return;
    Frame *f = &s->frames[--s->frame_count];
    free(f->items);
    memset(f, 0, sizeof(*f));
}

static void scope_free(Scope *s) {
    while (s->frame_count > 0) frame_pop(s);
    free(s->frames);
    free(s->globals);
    memset(s, 0, sizeof(*s));
}

static void scope_declare(Scope *s, const char *name, Value value) {
    if (s->frame_count > 0) {
        Frame *f = &s->frames[s->frame_count - 1];
        bindings_set(&f->items, &f->len, &f->cap, name, value);
    } else {
        bindings_set(&s->globals, &s->global_len, &s->global_cap, name, value);
    }
}

static void frame_declare(Scope *s, const char *name, Value value) {
    Frame *f = &s->frames[s->frame_count - 1];
    bindings_set(&f->items, &f->len, &f->cap, name, value);
}

static const Value *scope_lookup(Scope *s, const char *name) {
    for (int i = s->frame_count - 1; i >= 0; i--) {
        Frame *f = &s->frames[i];
        for (int j = f->len - 1; j >= 0; j--) {
            if (strcmp(f->items[j].name, name) == 0) return &f->items[j].value;
        }
    }
    for (int i = s->global_len - 1; i >= 0; i--) {
        if (strcmp(s->globals[i].name, name) == 0) return &s->globals[i].value;
    }
    return NULL;
}

static int scope_assign(Scope *s, const char *name, Value value) {
    for (int i = s->frame_count - 1; i >= 0; i--) {
        Frame *f = &s->frames[i];
        for (int j = f->len - 1; j >= 0; j--) {
            if (strcmp(f->items[j].name, name) == 0) {
                f->items[j].value = value;
                return 1;
            }
        }
    }
    for (int i = s->global_len - 1; i >= 0; i--) {
        if (strcmp(s->globals[i].name, name) == 0) {
            s->globals[i].value = value;
            return 1;
        }
    }
    return 0;
}

/* ------------------------------------------------------------------------- */
/* graf                                                                      */
/* ------------------------------------------------------------------------- */

typedef struct {
    int from;
    int to;
} Edge;

typedef struct Graph {
    const char *name;
    int line;
    char **nodes;
    int node_count;
    int node_cap;
    int **adj;
    int *adj_len;
    int *adj_cap;
    Edge *edges;
    int edge_count;
    int edge_cap;
} Graph;

typedef struct Function {
    const char *name;
    int line;
    char **params;
    int param_count;
    Block body;
} Function;

typedef struct {
    Arena *arena;
    Graph **graphs;
    int graph_count;
    int graph_cap;
    Function **functions;
    int func_count;
    int func_cap;
    int current_graph;
    StrBuf out;
    unsigned long long path_steps;
    int call_depth;
    int eval_depth;
    int stmt_depth;
} Engine;

static Graph *graph_new(Arena *a, const char *name, int line) {
    Graph *g = xmalloc(sizeof(Graph));
    memset(g, 0, sizeof(*g));
    g->name = name;
    g->line = line;
    (void)a;
    return g;
}

static void graph_free(Graph *g) {
    if (!g) return;
    for (int i = 0; i < g->node_count; i++) free(g->adj[i]);
    free(g->nodes);
    free(g->adj);
    free(g->adj_len);
    free(g->adj_cap);
    free(g->edges);
    free(g);
}

static void function_free(Function *f) { free(f); }

static int graph_find_node(const Graph *g, const char *name) {
    for (int i = 0; i < g->node_count; i++) {
        if (strcmp(g->nodes[i], name) == 0) return i;
    }
    return -1;
}

static int graph_add_node(Graph *g, const char *name) {
    int id = graph_find_node(g, name);
    if (id >= 0) return id;
    if (g->node_count == g->node_cap) {
        g->node_cap = g->node_cap ? g->node_cap * 2 : 8;
        g->nodes = xrealloc(g->nodes, (size_t)g->node_cap * sizeof(char *));
        g->adj = xrealloc(g->adj, (size_t)g->node_cap * sizeof(int *));
        g->adj_len = xrealloc(g->adj_len, (size_t)g->node_cap * sizeof(int));
        g->adj_cap = xrealloc(g->adj_cap, (size_t)g->node_cap * sizeof(int));
    }
    id = g->node_count++;
    g->nodes[id] = (char *)name;
    g->adj[id] = NULL;
    g->adj_len[id] = 0;
    g->adj_cap[id] = 0;
    return id;
}

static int graph_has_edge(const Graph *g, int from, int to) {
    for (int i = 0; i < g->edge_count; i++) {
        if (g->edges[i].from == from && g->edges[i].to == to) return 1;
    }
    return 0;
}

static void graph_add_edge(Graph *g, const char *from, const char *to) {
    int a = graph_add_node(g, from);
    int b = graph_add_node(g, to);
    if (graph_has_edge(g, a, b)) return;
    if (g->edge_count == g->edge_cap) {
        g->edge_cap = g->edge_cap ? g->edge_cap * 2 : 16;
        g->edges = xrealloc(g->edges, (size_t)g->edge_cap * sizeof(Edge));
    }
    g->edges[g->edge_count].from = a;
    g->edges[g->edge_count].to = b;
    g->edge_count++;
    if (g->adj_len[a] == g->adj_cap[a]) {
        g->adj_cap[a] = g->adj_cap[a] ? g->adj_cap[a] * 2 : 4;
        g->adj[a] = xrealloc(g->adj[a], (size_t)g->adj_cap[a] * sizeof(int));
    }
    g->adj[a][g->adj_len[a]++] = b;
}

static void engine_init(Engine *e, Arena *a) {
    memset(e, 0, sizeof(*e));
    e->arena = a;
    e->current_graph = -1;
    sb_init(&e->out);
}

static void engine_free(Engine *e) {
    for (int i = 0; i < e->graph_count; i++) graph_free(e->graphs[i]);
    free(e->graphs);
    for (int i = 0; i < e->func_count; i++) function_free(e->functions[i]);
    free(e->functions);
    sb_free(&e->out);
    memset(e, 0, sizeof(*e));
    e->current_graph = -1;
}

static int engine_find_graph(const Engine *e, const char *name) {
    for (int i = 0; i < e->graph_count; i++) {
        if (strcmp(e->graphs[i]->name, name) == 0) return i;
    }
    return -1;
}

static Function *engine_find_function(Engine *e, const char *name) {
    for (int i = 0; i < e->func_count; i++) {
        if (strcmp(e->functions[i]->name, name) == 0) return e->functions[i];
    }
    return NULL;
}

static int is_builtin_name(const char *name) {
    return strcmp(name, "panjang") == 0 || strcmp(name, "teks") == 0 ||
           strcmp(name, "tetangga") == 0 || strcmp(name, "derajat") == 0 ||
           strcmp(name, "ada_sisi") == 0 || strcmp(name, "baca") == 0;
}

static const char *op_symbol(int op) {
    switch (op) {
        case BIN_ADD: return "+";
        case BIN_SUB: return "-";
        case BIN_MUL: return "*";
        case BIN_DIV: return "/";
        case BIN_MOD: return "%";
        case BIN_EQ: return "==";
        case BIN_NE: return "!=";
        case BIN_LT: return "<";
        case BIN_LE: return "<=";
        case BIN_GT: return ">";
        case BIN_GE: return ">=";
        case BIN_AND: return "&&";
        case BIN_OR: return "||";
    }
    return "?";
}

/* ------------------------------------------------------------------------- */
/* pembacaan berkas                                                          */
/* ------------------------------------------------------------------------- */

/* Versi yang mengembalikan penunjuk arena. */
static const char *read_text_file_arena(Arena *a, const char *path, size_t *out_len,
                                        LangError *err, int line) {
    FILE *f = fopen(path, "rb");
    if (!f) {
        err_set(err, line, "tidak dapat membaca berkas '%s': %s", path, strerror(errno));
        return NULL;
    }
    StrBuf b;
    sb_init(&b);
    char chunk[65536];
    for (;;) {
        size_t n = fread(chunk, 1, sizeof(chunk), f);
        if (n > 0) sb_append(&b, chunk, n);
        if (n < sizeof(chunk)) {
            if (ferror(f)) {
                int saved = errno;
                fclose(f);
                sb_free(&b);
                err_set(err, line, "tidak dapat membaca berkas '%s': %s", path,
                        saved ? strerror(saved) : "galat baca");
                return NULL;
            }
            break;
        }
    }
    fclose(f);
    size_t len;
    char *raw = sb_take(&b, &len);
    if (!utf8_valid(raw, len)) {
        free(raw);
        err_set(err, line, "tidak dapat membaca berkas '%s': isi bukan UTF-8 yang valid", path);
        return NULL;
    }
    char *copy = arena_strndup(a, raw, len);
    free(raw);
    *out_len = len;
    return copy;
}

/* ------------------------------------------------------------------------- */
/* eksekusi                                                                  */
/* ------------------------------------------------------------------------- */

typedef struct {
    int kind; /* 0 = normal, 1 = return */
    Value value;
} Flow;

static Flow flow_normal(void) {
    Flow f;
    f.kind = 0;
    f.value = val_nil();
    return f;
}

static Flow flow_return(Value v) {
    Flow f;
    f.kind = 1;
    f.value = v;
    return f;
}

static int exec_body(Engine *e, Block *body, Scope *scope, Flow *flow, LangError *err);
static int exec_stmt(Engine *e, Stmt *s, Scope *scope, Flow *flow, LangError *err);
static int eval_expr(Engine *e, Expr *expr, Scope *scope, Value *out, LangError *err);

static int exec_scoped(Engine *e, Block *body, const char *b1, Value v1, const char *b2,
                       Value v2, int bindings, Scope *scope, Flow *flow, LangError *err) {
    frame_push(scope);
    if (bindings >= 1) frame_declare(scope, b1, v1);
    if (bindings >= 2) frame_declare(scope, b2, v2);
    int ok = exec_body(e, body, scope, flow, err);
    frame_pop(scope);
    return ok;
}

static int exec_graph_stmt(Engine *e, Stmt *s, LangError *err) {
    if (e->graph_count > 0) {
        int existing = engine_find_graph(e, s->as.graph.name);
        if (existing >= 0) {
            err_set(err, s->line, "graf '%s' ganda (pertama didefinisikan pada baris %d)",
                    s->as.graph.name, e->graphs[existing]->line);
            return 0;
        }
    }
    Graph *g = graph_new(e->arena, s->as.graph.name, s->line);
    for (int i = 0; i < s->as.graph.edge_count; i++) {
        graph_add_edge(g, s->as.graph.from[i], s->as.graph.to[i]);
    }
    if (e->graph_count == e->graph_cap) {
        e->graph_cap = e->graph_cap ? e->graph_cap * 2 : 8;
        e->graphs = xrealloc(e->graphs, (size_t)e->graph_cap * sizeof(Graph *));
    }
    e->graphs[e->graph_count++] = g;
    e->current_graph = e->graph_count - 1;
    return 1;
}

static int resolve_graph(Engine *e, const char *explicit_name, int line, int *out,
                         LangError *err) {
    if (explicit_name) {
        int id = engine_find_graph(e, explicit_name);
        if (id < 0) {
            err_set(err, line, "graf '%s' tidak terdefinisi", explicit_name);
            return 0;
        }
        *out = id;
        return 1;
    }
    if (e->current_graph < 0) {
        err_set(err, line, "tidak ada graf aktif; deklarasikan graf sebelum pernyataan ini");
        return 0;
    }
    *out = e->current_graph;
    return 1;
}

static int eval_node_arg(Engine *e, Expr *expr, Scope *scope, const char **out_name,
                         LangError *err) {
    Value v;
    if (!eval_expr(e, expr, scope, &v, err)) return 0;
    if (v.type != VAL_STR) {
        err_set(err, expr->line, "diharapkan nama simpul, ditemukan %s", value_type_name(&v));
        return 0;
    }
    *out_name = v.as.str.data;
    return 1;
}

static int exec_walk(Engine *e, Stmt *s, Scope *scope, Flow *flow, LangError *err) {
    int graph_id;
    if (!resolve_graph(e, s->as.walk.graph, s->line, &graph_id, err)) return 0;
    const char *start_name;
    if (!eval_node_arg(e, s->as.walk.from, scope, &start_name, err)) return 0;

    unsigned long long depth = 1;
    if (s->as.walk.depth) {
        Value dv;
        if (!eval_expr(e, s->as.walk.depth, scope, &dv, err)) return 0;
        if (dv.type != VAL_NUM || !isfinite(dv.as.num) || dv.as.num < 0.0 ||
            dv.as.num != trunc(dv.as.num) || dv.as.num > 1000000.0) {
            err_set(err, s->as.walk.depth->line,
                    "kedalaman harus bilangan bulat non-negatif");
            return 0;
        }
        depth = (unsigned long long)dv.as.num;
    }

    Graph *g = e->graphs[graph_id];
    int start = graph_find_node(g, start_name);
    if (start < 0) {
        err_set(err, s->line, "simpul '%s' tidak terdefinisi di graf '%s'", start_name, g->name);
        return 0;
    }

    int n = g->node_count;
    int *visited = xmalloc((size_t)(n > 0 ? n : 1) * sizeof(int));
    memset(visited, 0, (size_t)(n > 0 ? n : 1) * sizeof(int));
    typedef struct {
        int node;
        unsigned long long dist;
    } QueueItem;
    QueueItem *queue = xmalloc((size_t)(n > 0 ? n : 1) * sizeof(QueueItem));
    int head = 0, tail = 0;
    visited[start] = 1;
    queue[tail].node = start;
    queue[tail].dist = 0;
    tail++;

    int ok = 1;
    Flow local = flow_normal();
    while (head < tail) {
        int node = queue[head].node;
        unsigned long long dist = queue[head].dist;
        head++;

        frame_push(scope);
        frame_declare(scope, "simpul", val_str(g->nodes[node], strlen(g->nodes[node])));

        int show = 1;
        if (s->as.walk.filter) {
            Value fv;
            if (!eval_expr(e, s->as.walk.filter, scope, &fv, err)) {
                ok = 0;
                frame_pop(scope);
                break;
            }
            show = value_truthy(&fv);
        }

        int body_ok;
        if (show) {
            body_ok = exec_body(e, &s->as.walk.body, scope, &local, err);
        } else if (s->as.walk.else_body.len > 0) {
            body_ok = exec_body(e, &s->as.walk.else_body, scope, &local, err);
        } else {
            body_ok = 1;
            local = flow_normal();
        }
        frame_pop(scope);
        if (!body_ok) {
            ok = 0;
            break;
        }
        if (local.kind == 1) break;

        if (dist < depth) {
            for (int k = 0; k < g->adj_len[node]; k++) {
                int next = g->adj[node][k];
                if (!visited[next]) {
                    visited[next] = 1;
                    queue[tail].node = next;
                    queue[tail].dist = dist + 1;
                    tail++;
                }
            }
        }
    }

    free(visited);
    free(queue);
    if (!ok) return 0;
    if (local.kind == 1) {
        *flow = local;
    } else {
        *flow = flow_normal();
    }
    return 1;
}

static int emit_path(Engine *e, Graph *g, const int *path, int path_len, Block *body,
                     Scope *scope, Flow *flow, LangError *err) {
    Value *items = arena_alloc(e->arena, (size_t)(path_len > 0 ? path_len : 1) * sizeof(Value));
    for (int i = 0; i < path_len; i++) {
        items[i] = val_str(g->nodes[path[i]], strlen(g->nodes[path[i]]));
    }
    Value list = val_list(items, (size_t)path_len);
    frame_push(scope);
    frame_declare(scope, "simpul",
                  val_str(g->nodes[path[path_len - 1]], strlen(g->nodes[path[path_len - 1]])));
    frame_declare(scope, "jalur", list);
    int ok = exec_body(e, body, scope, flow, err);
    frame_pop(scope);
    return ok;
}

static int exec_path(Engine *e, Stmt *s, Scope *scope, Flow *flow, LangError *err) {
    int graph_id;
    if (!resolve_graph(e, s->as.path.graph, s->line, &graph_id, err)) return 0;
    const char *start_name;
    const char *end_name;
    if (!eval_node_arg(e, s->as.path.from, scope, &start_name, err)) return 0;
    if (!eval_node_arg(e, s->as.path.to, scope, &end_name, err)) return 0;
    Graph *g = e->graphs[graph_id];
    int start = graph_find_node(g, start_name);
    if (start < 0) {
        err_set(err, s->line, "simpul '%s' tidak terdefinisi di graf '%s'", start_name, g->name);
        return 0;
    }
    int end = graph_find_node(g, end_name);
    if (end < 0) {
        err_set(err, s->line, "simpul '%s' tidak terdefinisi di graf '%s'", end_name, g->name);
        return 0;
    }

    e->path_steps = 0;
    int n = g->node_count;
    int *visited = xmalloc((size_t)(n > 0 ? n : 1) * sizeof(int));
    memset(visited, 0, (size_t)(n > 0 ? n : 1) * sizeof(int));
    int *path = xmalloc((size_t)(n > 0 ? n : 1) * sizeof(int));
    typedef struct {
        int node;
        int edge;
    } StackItem;
    StackItem *stack = xmalloc((size_t)(n > 0 ? n : 1) * sizeof(StackItem));
    int path_len = 0;
    int stack_len = 0;

    path[path_len++] = start;
    visited[start] = 1;

    if (start == end) {
        /* emit_path memakai body dari pernyataan; lihat pemanggilan di bawah */
        goto emit_and_done;
    }

    stack[stack_len].node = start;
    stack[stack_len].edge = 0;
    stack_len++;

    for (;;) {
        if (stack_len == 0) break;
        int top = stack_len - 1;
        int node = stack[top].node;
        if (stack[top].edge < g->adj_len[node]) {
            int next_edge = stack[top].edge++;
            e->path_steps++;
            if (e->path_steps > PATH_STEP_LIMIT) {
                err_set(err, s->line, "pencarian jalur melebihi 100.000 langkah");
                goto fail;
            }
            int next = g->adj[node][next_edge];
            if (visited[next]) continue;
            visited[next] = 1;
            path[path_len++] = next;
            if (next == end) {
                if (!emit_path(e, g, path, path_len, &s->as.path.body, scope, flow, err)) goto fail;
                visited[next] = 0;
                path_len--;
                if (flow->kind == 1) {
                    free(visited);
                    free(path);
                    free(stack);
                    return 1;
                }
            } else {
                stack[stack_len].node = next;
                stack[stack_len].edge = 0;
                stack_len++;
            }
        } else {
            stack_len--;
            visited[node] = 0;
            path_len--;
        }
    }
    free(visited);
    free(path);
    free(stack);
    *flow = flow_normal();
    return 1;

emit_and_done:
    if (!emit_path(e, g, path, path_len, &s->as.path.body, scope, flow, err)) goto fail;
    free(visited);
    free(path);
    free(stack);
    return 1;

fail:
    free(visited);
    free(path);
    free(stack);
    return 0;
}

static int num_operand(const Value *v, int line, int op, double *out, LangError *err) {
    if (v->type != VAL_NUM) {
        err_set(err, line, "operator '%s' mengharapkan angka, ditemukan %s", op_symbol(op),
                value_type_name(v));
        return 0;
    }
    *out = v->as.num;
    return 1;
}

static int compare_strings(const Value *a, const Value *b) {
    size_t min = a->as.str.len < b->as.str.len ? a->as.str.len : b->as.str.len;
    int c = min ? memcmp(a->as.str.data, b->as.str.data, min) : 0;
    if (c < 0) return -1;
    if (c > 0) return 1;
    if (a->as.str.len < b->as.str.len) return -1;
    if (a->as.str.len > b->as.str.len) return 1;
    return 0;
}

static int eval_binary(Engine *e, int op, Expr *left, Expr *right, int line, Scope *scope,
                       Value *out, LangError *err) {
    if (op == BIN_AND) {
        Value lhs;
        if (!eval_expr(e, left, scope, &lhs, err)) return 0;
        if (!value_truthy(&lhs)) {
            *out = val_bool(0);
            return 1;
        }
        Value rhs;
        if (!eval_expr(e, right, scope, &rhs, err)) return 0;
        *out = val_bool(value_truthy(&rhs));
        return 1;
    }
    if (op == BIN_OR) {
        Value lhs;
        if (!eval_expr(e, left, scope, &lhs, err)) return 0;
        if (value_truthy(&lhs)) {
            *out = val_bool(1);
            return 1;
        }
        Value rhs;
        if (!eval_expr(e, right, scope, &rhs, err)) return 0;
        *out = val_bool(value_truthy(&rhs));
        return 1;
    }

    Value lhs, rhs;
    if (!eval_expr(e, left, scope, &lhs, err)) return 0;
    if (!eval_expr(e, right, scope, &rhs, err)) return 0;

    switch (op) {
        case BIN_ADD:
            if (lhs.type == VAL_NUM && rhs.type == VAL_NUM) {
                *out = val_num(lhs.as.num + rhs.as.num);
                return 1;
            }
            if (lhs.type == VAL_LIST && rhs.type == VAL_LIST) {
                size_t total = lhs.as.list.len + rhs.as.list.len;
                Value *items = arena_alloc(e->arena, (total ? total : 1) * sizeof(Value));
                for (size_t i = 0; i < lhs.as.list.len; i++) items[i] = lhs.as.list.items[i];
                for (size_t i = 0; i < rhs.as.list.len; i++) {
                    items[lhs.as.list.len + i] = rhs.as.list.items[i];
                }
                *out = val_list(items, total);
                return 1;
            }
            if (lhs.type == VAL_STR || rhs.type == VAL_STR) {
                StrBuf b;
                sb_init(&b);
                value_display(&lhs, &b);
                value_display(&rhs, &b);
                size_t len;
                char *raw = sb_take(&b, &len);
                char *copy = arena_strndup(e->arena, raw, len);
                free(raw);
                *out = val_str(copy, len);
                return 1;
            }
            err_set(err, line, "tidak dapat menjumlahkan %s dan %s", value_type_name(&lhs),
                    value_type_name(&rhs));
            return 0;
        case BIN_SUB:
        case BIN_MUL:
        case BIN_DIV:
        case BIN_MOD: {
            double a, b;
            if (!num_operand(&lhs, line, op, &a, err)) return 0;
            if (!num_operand(&rhs, line, op, &b, err)) return 0;
            if (op == BIN_SUB) {
                *out = val_num(a - b);
                return 1;
            }
            if (op == BIN_MUL) {
                *out = val_num(a * b);
                return 1;
            }
            if (op == BIN_DIV) {
                if (b == 0.0) {
                    err_set(err, line, "pembagian dengan nol");
                    return 0;
                }
                *out = val_num(a / b);
                return 1;
            }
            if (b == 0.0) {
                err_set(err, line, "modulo dengan nol");
                return 0;
            }
            *out = val_num(fmod(a, b));
            return 1;
        }
        case BIN_EQ:
            *out = val_bool(values_equal(&lhs, &rhs));
            return 1;
        case BIN_NE:
            *out = val_bool(!values_equal(&lhs, &rhs));
            return 1;
        case BIN_LT:
        case BIN_LE:
        case BIN_GT:
        case BIN_GE: {
            int result = 0;
            if (lhs.type == VAL_NUM && rhs.type == VAL_NUM) {
                double a = lhs.as.num, b = rhs.as.num;
                if (!isnan(a) && !isnan(b)) {
                    if (op == BIN_LT) result = a < b;
                    else if (op == BIN_LE) result = a <= b;
                    else if (op == BIN_GT) result = a > b;
                    else result = a >= b;
                }
            } else if (lhs.type == VAL_STR && rhs.type == VAL_STR) {
                int c = compare_strings(&lhs, &rhs);
                if (op == BIN_LT) result = c < 0;
                else if (op == BIN_LE) result = c <= 0;
                else if (op == BIN_GT) result = c > 0;
                else result = c >= 0;
            } else {
                err_set(err, line, "tidak dapat membandingkan %s dengan %s",
                        value_type_name(&lhs), value_type_name(&rhs));
                return 0;
            }
            *out = val_bool(result);
            return 1;
        }
        case BIN_AND:
        case BIN_OR:
            break;
    }
    return 0;
}

static int eval_index(Engine *e, Value target, Value position, int line, Value *out,
                      LangError *err) {
    unsigned long long index;
    if (position.type != VAL_NUM) {
        err_set(err, line, "indeks harus berupa angka, ditemukan %s",
                value_type_name(&position));
        return 0;
    }
    if (!isfinite(position.as.num) || position.as.num < 0.0 ||
        position.as.num != trunc(position.as.num)) {
        err_set(err, line, "indeks harus bilangan bulat non-negatif");
        return 0;
    }
    if (position.as.num > 1.8e19) {
        index = ULLONG_MAX;
    } else {
        index = (unsigned long long)position.as.num;
    }

    if (target.type == VAL_LIST) {
        if (index >= target.as.list.len) {
            err_set(err, line, "indeks %llu di luar rentang untuk daftar panjang %zu", index,
                    target.as.list.len);
            return 0;
        }
        *out = target.as.list.items[index];
        return 1;
    }
    if (target.type == VAL_STR) {
        size_t chars = utf8_count(target.as.str.data, target.as.str.len);
        if (index >= chars) {
            err_set(err, line, "indeks %llu di luar rentang untuk teks panjang %zu", index,
                    chars);
            return 0;
        }
        size_t start, len;
        if (!utf8_nth(target.as.str.data, target.as.str.len, (size_t)index, &start, &len)) {
            err_set(err, line, "indeks %llu di luar rentang untuk teks panjang %zu", index,
                    chars);
            return 0;
        }
        char *copy = arena_strndup(e->arena, target.as.str.data + start, len);
        *out = val_str(copy, len);
        return 1;
    }
    err_set(err, line, "tidak dapat mengindeks %s", value_type_name(&target));
    return 0;
}

static int check_arity(const char *name, int argc, int expected, int line, LangError *err) {
    if (argc == expected) return 1;
    err_set(err, line, "%s mengharapkan %d argumen, menerima %d", name, expected, argc);
    return 0;
}

static int graph_by_value(Engine *e, const Value *v, int line, Graph **out, LangError *err) {
    if (v->type != VAL_STR) {
        err_set(err, line, "diharapkan nama graf, ditemukan %s", value_type_name(v));
        return 0;
    }
    int id = engine_find_graph(e, v->as.str.data);
    if (id < 0) {
        err_set(err, line, "graf '%s' tidak terdefinisi", v->as.str.data);
        return 0;
    }
    *out = e->graphs[id];
    return 1;
}

static int node_by_value(Graph *g, const Value *v, int line, int *out, LangError *err) {
    if (v->type != VAL_STR) {
        err_set(err, line, "diharapkan nama simpul, ditemukan %s", value_type_name(v));
        return 0;
    }
    int id = graph_find_node(g, v->as.str.data);
    if (id < 0) {
        err_set(err, line, "undefined node '%s' in graph '%s'", v->as.str.data, g->name);
        return 0;
    }
    *out = id;
    return 1;
}

static int call_function(Engine *e, Function *fn, Value *values, int argc, int line,
                         Scope *caller, Value *out, LangError *err) {
    if (e->call_depth >= CALL_DEPTH_LIMIT) {
        err_set(err, line, "kedalaman panggilan melebihi %d", CALL_DEPTH_LIMIT);
        return 0;
    }
    e->call_depth++;

    Frame *saved_frames = caller->frames;
    int saved_count = caller->frame_count;
    int saved_cap = caller->frame_cap;
    caller->frames = NULL;
    caller->frame_count = 0;
    caller->frame_cap = 0;

    frame_push(caller);
    for (int i = 0; i < argc && i < fn->param_count; i++) {
        frame_declare(caller, fn->params[i], values[i]);
    }

    Flow flow = flow_normal();
    int ok = exec_body(e, &fn->body, caller, &flow, err);

    while (caller->frame_count > 0) frame_pop(caller);
    free(caller->frames);
    caller->frames = saved_frames;
    caller->frame_count = saved_count;
    caller->frame_cap = saved_cap;

    e->call_depth--;
    if (!ok) return 0;
    if (flow.kind == 1) {
        *out = flow.value;
    } else {
        *out = val_nil();
    }
    return 1;
}

static int eval_call(Engine *e, Expr *expr, Scope *scope, Value *out, LangError *err) {
    const char *name = expr->as.call.name;
    int argc = expr->as.call.argc;
    Value *values = xmalloc((size_t)(argc > 0 ? argc : 1) * sizeof(Value));
    for (int i = 0; i < argc; i++) {
        if (!eval_expr(e, expr->as.call.args[i], scope, &values[i], err)) {
            free(values);
            return 0;
        }
    }

    int ok = 0;
    if (strcmp(name, "panjang") == 0) {
        if (!check_arity(name, argc, 1, expr->line, err)) goto done;
        if (values[0].type == VAL_STR) {
            *out = val_num((double)utf8_count(values[0].as.str.data, values[0].as.str.len));
            ok = 1;
        } else if (values[0].type == VAL_LIST) {
            *out = val_num((double)values[0].as.list.len);
            ok = 1;
        } else {
            err_set(err, expr->line, "panjang mengharapkan teks atau daftar, ditemukan %s",
                    value_type_name(&values[0]));
        }
    } else if (strcmp(name, "teks") == 0) {
        if (!check_arity(name, argc, 1, expr->line, err)) goto done;
        size_t len;
        char *s = value_to_string(e->arena, &values[0], &len);
        *out = val_str(s, len);
        ok = 1;
    } else if (strcmp(name, "baca") == 0) {
        if (!check_arity(name, argc, 1, expr->line, err)) goto done;
        if (values[0].type != VAL_STR) {
            err_set(err, expr->line, "baca mengharapkan teks jalur berkas, ditemukan %s",
                    value_type_name(&values[0]));
            goto done;
        }
        if (memchr(values[0].as.str.data, '\0', values[0].as.str.len)) {
            err_set(err, expr->line, "tidak dapat membaca berkas '%s': jalur mengandung NUL",
                    values[0].as.str.data);
            goto done;
        }
        size_t flen;
        const char *data = read_text_file_arena(e->arena, values[0].as.str.data, &flen, err,
                                                expr->line);
        if (!data) goto done;
        *out = val_str(data, flen);
        ok = 1;
    } else if (strcmp(name, "tetangga") == 0) {
        if (!check_arity(name, argc, 2, expr->line, err)) goto done;
        Graph *g;
        int node;
        if (!graph_by_value(e, &values[0], expr->line, &g, err)) goto done;
        if (!node_by_value(g, &values[1], expr->line, &node, err)) goto done;
        int count = g->adj_len[node];
        Value *items = arena_alloc(e->arena, (size_t)(count > 0 ? count : 1) * sizeof(Value));
        for (int i = 0; i < count; i++) {
            items[i] = val_str(g->nodes[g->adj[node][i]], strlen(g->nodes[g->adj[node][i]]));
        }
        *out = val_list(items, (size_t)count);
        ok = 1;
    } else if (strcmp(name, "derajat") == 0) {
        if (!check_arity(name, argc, 2, expr->line, err)) goto done;
        Graph *g;
        int node;
        if (!graph_by_value(e, &values[0], expr->line, &g, err)) goto done;
        if (!node_by_value(g, &values[1], expr->line, &node, err)) goto done;
        *out = val_num((double)g->adj_len[node]);
        ok = 1;
    } else if (strcmp(name, "ada_sisi") == 0) {
        if (!check_arity(name, argc, 3, expr->line, err)) goto done;
        Graph *g;
        int from, to;
        if (!graph_by_value(e, &values[0], expr->line, &g, err)) goto done;
        if (!node_by_value(g, &values[1], expr->line, &from, err)) goto done;
        if (!node_by_value(g, &values[2], expr->line, &to, err)) goto done;
        *out = val_bool(graph_has_edge(g, from, to));
        ok = 1;
    } else {
        Function *fn = engine_find_function(e, name);
        if (!fn) {
            err_set(err, expr->line, "fungsi tak dikenal '%s'", name);
            goto done;
        }
        if (argc != fn->param_count) {
            err_set(err, expr->line, "fungsi '%s' mengharapkan %d argumen, menerima %d", fn->name,
                    fn->param_count, argc);
            goto done;
        }
        ok = call_function(e, fn, values, argc, expr->line, scope, out, err);
    }

done:
    free(values);
    return ok;
}

static int eval_expr_inner(Engine *e, Expr *expr, Scope *scope, Value *out, LangError *err);

static int eval_expr(Engine *e, Expr *expr, Scope *scope, Value *out, LangError *err) {
    if (e->eval_depth >= EVAL_DEPTH_LIMIT) {
        err_set(err, expr->line, "ekspresi terlalu dalam (maks %d)", EVAL_DEPTH_LIMIT);
        return 0;
    }
    e->eval_depth++;
    int ok = eval_expr_inner(e, expr, scope, out, err);
    e->eval_depth--;
    return ok;
}

static int eval_expr_inner(Engine *e, Expr *expr, Scope *scope, Value *out, LangError *err) {
    switch (expr->kind) {
        case EX_NUM:
            *out = val_num(expr->as.num);
            return 1;
        case EX_STR:
            *out = val_str(expr->as.str.data, expr->as.str.len);
            return 1;
        case EX_BOOL:
            *out = val_bool(expr->as.boolean);
            return 1;
        case EX_NIL:
            *out = val_nil();
            return 1;
        case EX_IDENT: {
            const Value *v = scope_lookup(scope, expr->as.ident);
            if (v) {
                *out = *v;
            } else {
                *out = val_str(expr->as.ident, strlen(expr->as.ident));
            }
            return 1;
        }
        case EX_LIST: {
            int n = expr->as.list.len;
            Value *items = arena_alloc(e->arena, (size_t)(n > 0 ? n : 1) * sizeof(Value));
            for (int i = 0; i < n; i++) {
                if (!eval_expr(e, expr->as.list.items[i], scope, &items[i], err)) return 0;
            }
            *out = val_list(items, (size_t)n);
            return 1;
        }
        case EX_UNARY: {
            Value v;
            if (!eval_expr(e, expr->as.unary.expr, scope, &v, err)) return 0;
            if (expr->as.unary.op == UN_NOT) {
                *out = val_bool(!value_truthy(&v));
                return 1;
            }
            if (v.type != VAL_NUM) {
                err_set(err, expr->line, "tidak dapat menegasikan %s", value_type_name(&v));
                return 0;
            }
            *out = val_num(-v.as.num);
            return 1;
        }
        case EX_BINARY:
            return eval_binary(e, expr->as.binary.op, expr->as.binary.left,
                               expr->as.binary.right, expr->line, scope, out, err);
        case EX_CALL:
            return eval_call(e, expr, scope, out, err);
        case EX_INDEX: {
            Value base, idx;
            if (!eval_expr(e, expr->as.index.base, scope, &base, err)) return 0;
            if (!eval_expr(e, expr->as.index.index, scope, &idx, err)) return 0;
            return eval_index(e, base, idx, expr->line, out, err);
        }
    }
    return 0;
}

static int exec_stmt_inner(Engine *e, Stmt *s, Scope *scope, Flow *flow, LangError *err);

static int exec_stmt(Engine *e, Stmt *s, Scope *scope, Flow *flow, LangError *err) {
    if (e->stmt_depth >= STMT_DEPTH_LIMIT) {
        err_set(err, s->line, "blok bersarang terlalu dalam (maks %d)", STMT_DEPTH_LIMIT);
        return 0;
    }
    e->stmt_depth++;
    int ok = exec_stmt_inner(e, s, scope, flow, err);
    e->stmt_depth--;
    return ok;
}

static int exec_stmt_inner(Engine *e, Stmt *s, Scope *scope, Flow *flow, LangError *err) {
    *flow = flow_normal();
    switch (s->kind) {
        case ST_GRAPH:
            return exec_graph_stmt(e, s, err);
        case ST_FUNCTION:
            return 1;
        case ST_LET: {
            Value v;
            if (!eval_expr(e, s->as.binding.value, scope, &v, err)) return 0;
            scope_declare(scope, s->as.binding.name, v);
            return 1;
        }
        case ST_ASSIGN: {
            Value v;
            if (!eval_expr(e, s->as.binding.value, scope, &v, err)) return 0;
            if (!scope_assign(scope, s->as.binding.name, v)) {
                err_set(err, s->line, "variabel '%s' belum dideklarasikan",
                        s->as.binding.name);
                return 0;
            }
            return 1;
        }
        case ST_PRINT: {
            Value v;
            if (!eval_expr(e, s->as.print.value, scope, &v, err)) return 0;
            value_display(&v, &e->out);
            sb_append_char(&e->out, '\n');
            return 1;
        }
        case ST_EVAL: {
            Value v;
            return eval_expr(e, s->as.eval.expr, scope, &v, err);
        }
        case ST_RETURN: {
            Value v = val_nil();
            if (s->as.ret.has_value) {
                if (!eval_expr(e, s->as.ret.value, scope, &v, err)) return 0;
            }
            if (e->call_depth == 0) {
                err_set(err, s->line, "'kembalikan' hanya berlaku di dalam fungsi");
                return 0;
            }
            *flow = flow_return(v);
            return 1;
        }
        case ST_IF: {
            Value cond;
            if (!eval_expr(e, s->as.ifs.cond, scope, &cond, err)) return 0;
            if (value_truthy(&cond)) {
                return exec_scoped(e, &s->as.ifs.body, NULL, val_nil(), NULL, val_nil(), 0,
                                   scope, flow, err);
            }
            if (s->as.ifs.else_body.len > 0) {
                return exec_scoped(e, &s->as.ifs.else_body, NULL, val_nil(), NULL, val_nil(), 0,
                                   scope, flow, err);
            }
            return 1;
        }
        case ST_WHILE: {
            unsigned long long iterations = 0;
            for (;;) {
                Value cond;
                if (!eval_expr(e, s->as.whiles.cond, scope, &cond, err)) return 0;
                if (!value_truthy(&cond)) break;
                iterations++;
                if (iterations > LOOP_LIMIT) {
                    err_set(err, s->line, "perulangan melebihi %llu iterasi", LOOP_LIMIT);
                    return 0;
                }
                Flow inner;
                if (!exec_scoped(e, &s->as.whiles.body, NULL, val_nil(), NULL, val_nil(), 0,
                                 scope, &inner, err)) {
                    return 0;
                }
                if (inner.kind == 1) {
                    *flow = inner;
                    return 1;
                }
            }
            return 1;
        }
        case ST_WALK:
            return exec_walk(e, s, scope, flow, err);
        case ST_PATH:
            return exec_path(e, s, scope, flow, err);
    }
    return 1;
}

static int exec_body(Engine *e, Block *body, Scope *scope, Flow *flow, LangError *err) {
    *flow = flow_normal();
    for (int i = 0; i < body->len; i++) {
        Flow local;
        if (!exec_stmt(e, body->items[i], scope, &local, err)) return 0;
        if (local.kind == 1) {
            *flow = local;
            return 1;
        }
    }
    return 1;
}

static int register_functions(Engine *e, Program *program, LangError *err) {
    for (int i = 0; i < program->len; i++) {
        Stmt *s = program->stmts[i];
        if (s->kind != ST_FUNCTION) continue;
        if (is_builtin_name(s->as.func.name)) {
            err_set(err, s->line, "nama fungsi '%s' sudah dipakai fungsi bawaan",
                    s->as.func.name);
            return 0;
        }
        Function *existing = engine_find_function(e, s->as.func.name);
        if (existing) {
            err_set(err, s->line, "fungsi '%s' ganda (pertama didefinisikan pada baris %d)",
                    s->as.func.name, existing->line);
            return 0;
        }
        for (int a = 0; a < s->as.func.param_count; a++) {
            for (int b = 0; b < a; b++) {
                if (strcmp(s->as.func.params[a], s->as.func.params[b]) == 0) {
                    err_set(err, s->line, "parameter '%s' ganda pada fungsi '%s'",
                            s->as.func.params[a], s->as.func.name);
                    return 0;
                }
            }
        }
        Function *fn = xmalloc(sizeof(Function));
        fn->name = s->as.func.name;
        fn->line = s->line;
        fn->params = s->as.func.params;
        fn->param_count = s->as.func.param_count;
        fn->body = s->as.func.body;
        if (e->func_count == e->func_cap) {
            e->func_cap = e->func_cap ? e->func_cap * 2 : 8;
            e->functions = xrealloc(e->functions, (size_t)e->func_cap * sizeof(Function *));
        }
        e->functions[e->func_count++] = fn;
    }
    return 1;
}

static int engine_run_program(Engine *e, Program *program, Scope *scope, LangError *err) {
    sb_reset(&e->out);
    if (!register_functions(e, program, err)) return 0;
    for (int i = 0; i < program->len; i++) {
        Stmt *s = program->stmts[i];
        if (s->kind == ST_FUNCTION) continue;
        Flow flow;
        if (!exec_stmt(e, s, scope, &flow, err)) return 0;
        if (flow.kind == 1) {
            err_set(err, s->line, "'kembalikan' hanya berlaku di dalam fungsi");
            return 0;
        }
    }
    return 1;
}

static int engine_run_source(Engine *e, Scope *scope, const char *src, size_t len,
                             LangError *err) {
    sb_reset(&e->out);
    Program program;
    if (!parse_program(e->arena, src, len, &program, err)) return 0;
    return engine_run_program(e, &program, scope, err);
}

/* Jalankan sumber dengan arena/mesin baru; hasil string malloc, atau galat. */
static int run_capture(const char *src, size_t len, char **out, size_t *out_len,
                       LangError *err) {
    Arena arena;
    arena_init(&arena);
    Engine engine;
    engine_init(&engine, &arena);
    Scope scope;
    scope_init(&scope);
    int ok = engine_run_source(&engine, &scope, src, len, err);
    if (ok) {
        *out = sb_take(&engine.out, out_len);
    }
    scope_free(&scope);
    engine_free(&engine);
    arena_free(&arena);
    return ok;
}

/* ------------------------------------------------------------------------- */
/* sumber tertanam untuk REPL                                                */
/* ------------------------------------------------------------------------- */

static const char EXAMPLE_KELUARGA[] =
    "# Atlas keluarga — tiga cara membaca sisi yang sama.\n"
    "graf keluarga {\n"
    "  ibu -> budi\n"
    "  ibu -> citra\n"
    "  budi -> dewi\n"
    "  citra -> eka\n"
    "  dewi -> eka\n"
    "}\n"
    "\n"
    "cetak \"anak dari ibu:\"\n"
    "jelajahi dari ibu kedalaman 1 {\n"
    "  cetak simpul\n"
    "}\n"
    "\n"
    "cetak \"dua langkah dari ibu:\"\n"
    "jelajahi dari ibu kedalaman 2 {\n"
    "  cetak simpul\n"
    "}\n"
    "\n"
    "cetak \"rute dari ibu ke eka:\"\n"
    "jalur dari ibu ke eka {\n"
    "  cetak jalur\n"
    "}\n";

static const char EXAMPLE_SOSIAL[] =
    "# Jaringan sosial — fungsi pengguna, perulangan, rekursi, dan penyaring.\n"
    "graf kru {\n"
    "  ada -> budi\n"
    "  ada -> citra\n"
    "  budi -> dewi\n"
    "  citra -> dewi\n"
    "  dewi -> eka\n"
    "  eka -> ada\n"
    "}\n"
    "\n"
    "graf lab {\n"
    "  lin -> omar\n"
    "  lin -> priya\n"
    "  omar -> priya\n"
    "}\n"
    "\n"
    "# Fungsi pengguna: menjumlahkan derajat keluar sepanjang daftar simpul.\n"
    "fungsi total_derajat(g, daftar) {\n"
    "  tetapkan i = 0\n"
    "  tetapkan jumlah = 0\n"
    "  selama i < panjang(daftar) {\n"
    "    ubah jumlah = jumlah + derajat(g, daftar[i])\n"
    "    ubah i = i + 1\n"
    "  }\n"
    "  kembalikan jumlah\n"
    "}\n"
    "\n"
    "# Rekursi: kedalaman rantai terpanjang yang bisa diikuti dari sebuah simpul.\n"
    "fungsi kedalaman(g, simpul) {\n"
    "  tetapkan anak = tetangga(g, simpul)\n"
    "  jika panjang(anak) == 0 maka {\n"
    "    kembalikan 0\n"
    "  }\n"
    "  kembalikan 1 + kedalaman(g, anak[0])\n"
    "}\n"
    "\n"
    "cetak \"derajat kru ada: \" + teks(derajat(kru, ada))\n"
    "cetak \"tetangga ada: \" + teks(tetangga(kru, ada))\n"
    "cetak \"apakah eka -> ada? \" + teks(ada_sisi(kru, eka, ada))\n"
    "cetak \"total derajat kru: \" + teks(total_derajat(kru, [\"ada\", \"budi\", \"dewi\"]))\n"
    "cetak \"kedalaman lab dari lin: \" + teks(kedalaman(lab, lin))\n"
    "\n"
    "jelajahi dalam kru dari ada kedalaman 3 jika simpul != \"dewi\" maka {\n"
    "  cetak \"jangkau \" + simpul\n"
    "} lain {\n"
    "  cetak \"lewati \" + simpul\n"
    "}\n"
    "\n"
    "jelajahi dalam lab dari lin kedalaman 2 {\n"
    "  tetapkan label = \"lab: \" + simpul\n"
    "  cetak label\n"
    "}\n"
    "\n"
    "jalur dalam kru dari ada ke eka {\n"
    "  cetak jalur\n"
    "}\n";

static const char EXAMPLE_SIKLUS[] =
    "# Pantau siklus — perulangan sah; jalur sederhana tidak pernah berulang.\n"
    "graf orbit {\n"
    "  alfa -> beta\n"
    "  beta -> gamma\n"
    "  gamma -> alfa\n"
    "  alfa -> delta\n"
    "  delta -> gamma\n"
    "}\n"
    "\n"
    "cetak \"jejak dari alfa (kedalaman 3):\"\n"
    "jelajahi dari alfa kedalaman 3 {\n"
    "  cetak simpul\n"
    "}\n"
    "\n"
    "cetak \"rute sederhana alfa -> gamma:\"\n"
    "jalur dari alfa ke gamma {\n"
    "  cetak jalur\n"
    "}\n"
    "\n"
    "cetak \"sisi balik gamma -> alfa: \" + teks(ada_sisi(orbit, gamma, alfa))\n"
    "cetak \"derajat keluar gamma: \" + teks(derajat(orbit, gamma))\n"
    "cetak \"gamma menuju: \" + teks(tetangga(orbit, gamma))\n";

static const char EXAMPLE_BERKAS_DATA[] =
    "alfa -> beta\n"
    "beta -> gamma\n"
    "gamma -> delta\n";

static const char EXAMPLE_BERKAS_PREFIX[] =
    "# Membaca berkas teks, lalu mengolahnya dengan fungsi dan perulangan.\n"
    "tetapkan isi = baca(\"";

static const char EXAMPLE_BERKAS_SUFFIX[] =
    "\")\n"
    "\n"
    "cetak \"isi berkas:\"\n"
    "cetak isi\n"
    "\n"
    "fungsi hitung_baris(teks) {\n"
    "  tetapkan i = 0\n"
    "  tetapkan baris = 0\n"
    "  selama i < panjang(teks) {\n"
    "    jika teks[i] == \"\\n\" maka {\n"
    "      ubah baris = baris + 1\n"
    "    }\n"
    "    ubah i = i + 1\n"
    "  }\n"
    "  kembalikan baris\n"
    "}\n"
    "\n"
    "fungsi hitung_simpul(teks) {\n"
    "  tetapkan i = 0\n"
    "  tetapkan jumlah = 0\n"
    "  selama i < panjang(teks) {\n"
    "    jika teks[i] == \"-\" && i + 1 < panjang(teks) && teks[i + 1] == \">\" maka {\n"
    "      ubah jumlah = jumlah + 1\n"
    "    }\n"
    "    ubah i = i + 1\n"
    "  }\n"
    "  kembalikan jumlah * 2\n"
    "}\n"
    "\n"
    "cetak \"jumlah baris: \" + teks(hitung_baris(isi))\n"
    "cetak \"perkiraan simpul: \" + teks(hitung_simpul(isi))\n"
    "cetak \"panjang isi: \" + teks(panjang(isi))\n";

static char g_example_data_path[4096];
static int g_temp_registered = 0;

static void cleanup_example_data(void) {
    if (g_example_data_path[0]) {
        unlink(g_example_data_path);
        g_example_data_path[0] = '\0';
    }
}

static const char *ensure_example_data(void) {
    if (g_example_data_path[0]) return g_example_data_path;
    char tmpl[4096];
    snprintf(tmpl, sizeof(tmpl), "/tmp/fathom-c-XXXXXX");
    int fd = mkstemp(tmpl);
    if (fd < 0) return NULL;
    const char *data = EXAMPLE_BERKAS_DATA;
    size_t len = strlen(data);
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, data + off, len - off);
        if (n <= 0) {
            close(fd);
            unlink(tmpl);
            return NULL;
        }
        off += (size_t)n;
    }
    close(fd);
    snprintf(g_example_data_path, sizeof(g_example_data_path), "%s", tmpl);
    if (!g_temp_registered) {
        atexit(cleanup_example_data);
        g_temp_registered = 1;
    }
    return g_example_data_path;
}

static char *example_berkas_source(void) {
    const char *path = ensure_example_data();
    if (!path) return NULL;
    StrBuf b;
    sb_init(&b);
    sb_append_cstr(&b, EXAMPLE_BERKAS_PREFIX);
    sb_append_cstr(&b, path);
    sb_append_cstr(&b, EXAMPLE_BERKAS_SUFFIX);
    size_t len;
    char *out = sb_take(&b, &len);
    (void)len;
    return out;
}

static int count_lines(const char *s) {
    int n = 0;
    for (const char *p = s; *p; p++) {
        if (*p == '\n') n++;
    }
    if (s[0] && s[strlen(s) - 1] != '\n') n++;
    return n;
}

/* ------------------------------------------------------------------------- */
/* pembacaan / penulisan berkas untuk CLI                                    */
/* ------------------------------------------------------------------------- */

static int read_file_bytes(const char *path, char **out, size_t *out_len, char *errbuf,
                           size_t errsz) {
    FILE *f = fopen(path, "rb");
    if (!f) {
        snprintf(errbuf, errsz, "%s", strerror(errno));
        return 0;
    }
    StrBuf b;
    sb_init(&b);
    char chunk[65536];
    for (;;) {
        size_t n = fread(chunk, 1, sizeof(chunk), f);
        if (n > 0) sb_append(&b, chunk, n);
        if (n < sizeof(chunk)) {
            if (ferror(f)) {
                int saved = errno;
                fclose(f);
                sb_free(&b);
                snprintf(errbuf, errsz, "%s", saved ? strerror(saved) : "galat baca");
                return 0;
            }
            break;
        }
    }
    fclose(f);
    size_t len;
    char *raw = sb_take(&b, &len);
    if (!utf8_valid(raw, len)) {
        free(raw);
        snprintf(errbuf, errsz, "isi bukan UTF-8 yang valid");
        return 0;
    }
    *out = raw;
    *out_len = len;
    return 1;
}

static int write_file_bytes(const char *path, const char *data, size_t len, char *errbuf,
                            size_t errsz) {
    FILE *f = fopen(path, "wb");
    if (!f) {
        snprintf(errbuf, errsz, "%s", strerror(errno));
        return 0;
    }
    size_t off = 0;
    while (off < len) {
        size_t n = fwrite(data + off, 1, len - off, f);
        if (n == 0) {
            int saved = errno;
            fclose(f);
            snprintf(errbuf, errsz, "%s", saved ? strerror(saved) : "galat tulis");
            return 0;
        }
        off += n;
    }
    if (fclose(f) != 0) {
        snprintf(errbuf, errsz, "%s", strerror(errno));
        return 0;
    }
    return 1;
}

/* ------------------------------------------------------------------------- */
/* CLI: run/eval                                                             */
/* ------------------------------------------------------------------------- */

static void print_engine_output(Engine *e) {
    if (e->out.len > 0 && e->out.data) {
        fwrite(e->out.data, 1, e->out.len, stdout);
    }
    fflush(stdout);
}

static int run_source_cli(const char *src, size_t len) {
    Arena arena;
    arena_init(&arena);
    Engine engine;
    engine_init(&engine, &arena);
    Scope scope;
    scope_init(&scope);
    LangError err;
    memset(&err, 0, sizeof(err));
    int ok = engine_run_source(&engine, &scope, src, len, &err);
    if (!ok) {
        report_lang_error(&err);
    } else {
        print_engine_output(&engine);
    }
    scope_free(&scope);
    engine_free(&engine);
    arena_free(&arena);
    return ok ? 0 : 1;
}

static int run_file_cli(const char *path) {
    char *src = NULL;
    size_t len = 0;
    char errbuf[512];
    if (!read_file_bytes(path, &src, &len, errbuf, sizeof(errbuf))) {
        fprintf(stderr, "Fathom error [line 1]: tidak dapat membaca '%s': %s\n", path, errbuf);
        return 1;
    }
    int rc = run_source_cli(src, len);
    free(src);
    return rc;
}

static int read_stdin_all(char **out, size_t *out_len) {
    StrBuf b;
    sb_init(&b);
    char chunk[65536];
    for (;;) {
        size_t n = fread(chunk, 1, sizeof(chunk), stdin);
        if (n > 0) sb_append(&b, chunk, n);
        if (n < sizeof(chunk)) {
            if (ferror(stdin)) {
                sb_free(&b);
                return 0;
            }
            break;
        }
    }
    *out = sb_take(&b, out_len);
    return 1;
}

/* ------------------------------------------------------------------------- */
/* REPL                                                                      */
/* ------------------------------------------------------------------------- */

typedef struct {
    Arena arena;
    Engine engine;
    Scope scope;
    StrBuf buffer;
    int interactive;
    int exit_requested;
} Repl;

static void repl_init(Repl *r, int interactive) {
    arena_init(&r->arena);
    engine_init(&r->engine, &r->arena);
    scope_init(&r->scope);
    sb_init(&r->buffer);
    r->interactive = interactive;
    r->exit_requested = 0;
}

static void repl_free(Repl *r) {
    scope_free(&r->scope);
    engine_free(&r->engine);
    arena_free(&r->arena);
    sb_free(&r->buffer);
}

static void repl_reset(Repl *r) {
    int interactive = r->interactive;
    repl_free(r);
    repl_init(r, interactive);
}

static int repl_run_buffer(Repl *r) {
    if (r->buffer.len == 0) {
        if (r->interactive) printf("buffer kosong\n");
        return 1;
    }
    LangError err;
    memset(&err, 0, sizeof(err));
    int ok = engine_run_source(&r->engine, &r->scope, r->buffer.data, r->buffer.len, &err);
    if (!ok) {
        report_lang_error(&err);
        sb_reset(&r->buffer);
        return 0;
    }
    print_engine_output(&r->engine);
    sb_reset(&r->buffer);
    return 1;
}

/* Pindai keseimbangan blok dan status string pada buffer REPL. */
static void source_scan(const char *src, size_t len, int *depth_out, int *in_string_out) {
    int depth = 0;
    int in_string = 0;
    int in_comment = 0;
    for (size_t i = 0; i < len; i++) {
        char c = src[i];
        if (in_comment) {
            if (c == '\n') in_comment = 0;
            continue;
        }
        if (in_string) {
            if (c == '\\') {
                i++;
                continue;
            }
            if (c == '"') in_string = 0;
            continue;
        }
        if (c == '#') {
            in_comment = 1;
            continue;
        }
        if (c == '/' && i + 1 < len && src[i + 1] == '/') {
            in_comment = 1;
            i++;
            continue;
        }
        if (c == '"') {
            in_string = 1;
            continue;
        }
        if (c == '{' || c == '(' || c == '[') depth++;
        else if (c == '}' || c == ')' || c == ']') {
            if (depth > 0) depth--;
        }
    }
    *depth_out = depth;
    *in_string_out = in_string;
}

/* Apakah sumber masih menunggu penutup blok/teks? */
static int source_incomplete(const char *src, size_t len) {
    int depth = 0, in_string = 0;
    source_scan(src, len, &depth, &in_string);
    return in_string || depth > 0;
}

static void print_help(void) {
    printf("BANTUAN FATHOM C\n");
    printf("\n");
    printf("Baris sumber langsung dijalankan bila blok sudah seimbang.\n");
    printf("Blok multi-baris dilanjutkan dengan prompt ...>.\n");
    printf("\n");
    printf("Perintah:\n");
    printf("  bantuan              tampilkan bantuan ini\n");
    printf("  contoh [N]           daftar contoh atau muat contoh 1..4\n");
    printf("  jalankan [BERKAS]    jalankan buffer; BERKAS dijalankan di sesi baru\n");
    printf("  muat BERKAS          muat berkas ke buffer tanpa menjalankan\n");
    printf("  simpan BERKAS        simpan buffer ke berkas\n");
    printf("  batal                kosongkan buffer saat ini\n");
    printf("  bersihkan            kosongkan buffer\n");
    printf("  reset                hapus variabel, graf, dan fungsi sesi\n");
    printf("  status               ringkasan keadaan sesi\n");
    printf("  daftar               daftar contoh bawaan\n");
    printf("  keluar               keluar dari REPL\n");
    printf("\n");
    printf("Bahasa: graf, jelajahi, jalur, tetapkan, ubah, jika/lain,\n");
    printf("        selama, fungsi, kembalikan, cetak, baca.\n");
    printf("Semua perintah dapat ditulis dengan awalan ':'.\n");
}

static void print_examples(void) {
    printf("contoh: 1 keluarga — graf, BFS, dan jalur\n");
    printf("contoh: 2 sosial  — fungsi, rekursi, dan penyaring\n");
    printf("contoh: 3 siklus  — siklus dan jalur sederhana\n");
    printf("contoh: 4 berkas  — baca berkas teks (data tertanam)\n");
}

static void repl_status(Repl *r) {
    printf("status: %d graf, %d fungsi, %d variabel global, buffer %zu bita\n",
           r->engine.graph_count, r->engine.func_count, r->scope.global_len, r->buffer.len);
    if (r->engine.current_graph >= 0) {
        printf("graf aktif: %s\n", r->engine.graphs[r->engine.current_graph]->name);
    } else {
        printf("graf aktif: (belum ada)\n");
    }
    if (r->buffer.len > 0) {
        printf("buffer berisi %d baris\n", count_lines(r->buffer.data));
    }
}

static int load_example(Repl *r, int n) {
    const char *src = NULL;
    char *allocated = NULL;
    const char *label = NULL;
    switch (n) {
        case 1:
            src = EXAMPLE_KELUARGA;
            label = "keluarga";
            break;
        case 2:
            src = EXAMPLE_SOSIAL;
            label = "sosial";
            break;
        case 3:
            src = EXAMPLE_SIKLUS;
            label = "siklus";
            break;
        case 4:
            allocated = example_berkas_source();
            if (!allocated) {
                fprintf(stderr, "Fathom error: tidak dapat menyiapkan data contoh berkas\n");
                return 0;
            }
            src = allocated;
            label = "berkas";
            break;
        default:
            fprintf(stderr, "contoh: nomor harus 1..4\n");
            return 0;
    }
    sb_reset(&r->buffer);
    sb_append_cstr(&r->buffer, src);
    printf("contoh %d dimuat: %s (%d baris) — ketik jalankan\n", n, label, count_lines(src));
    free(allocated);
    return 1;
}

static int run_file_fresh(const char *path) {
    char *src = NULL;
    size_t len = 0;
    char errbuf[512];
    if (!read_file_bytes(path, &src, &len, errbuf, sizeof(errbuf))) {
        fprintf(stderr, "Fathom error [line 1]: tidak dapat membaca '%s': %s\n", path, errbuf);
        return 0;
    }
    int rc = run_source_cli(src, len);
    free(src);
    return rc == 0;
}

static const char *command_word(const char *line) {
    static const char *words[] = {
        "bantuan", "contoh", "jalankan", "muat", "simpan", "batal",
        "bersihkan", "reset", "status", "daftar", "keluar", "q", "quit",
        "exit", "help", NULL};
    for (int i = 0; words[i]; i++) {
        if (str_ieq(line, words[i])) return words[i];
    }
    return NULL;
}

/* Kembalikan 1 bila baris diperlakukan sebagai perintah. */
static int handle_command(Repl *r, const char *line) {
    const char *p = line;
    while (*p == ' ' || *p == '\t') p++;
    const char *start = p;
    int had_colon = 0;
    if (*p == ':') {
        had_colon = 1;
        p++;
        while (*p == ' ' || *p == '\t') p++;
        start = p;
    }
    char word[64];
    size_t wi = 0;
    while (*p && *p != ' ' && *p != '\t' && *p != '\n' && *p != '\r' &&
           wi + 1 < sizeof(word)) {
        word[wi++] = *p++;
    }
    word[wi] = '\0';
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r') p++;
    const char *arg = p;
    /* buang spasi ekor */
    char *argbuf = xstrdup(arg);
    size_t alen = strlen(argbuf);
    while (alen > 0 && (argbuf[alen - 1] == ' ' || argbuf[alen - 1] == '\t' ||
                        argbuf[alen - 1] == '\n' || argbuf[alen - 1] == '\r')) {
        argbuf[--alen] = '\0';
    }

    const char *known = command_word(word);
    if (!known) {
        if (had_colon) {
            printf("perintah tak dikenal: %s\n", word);
            printf("ketik bantuan untuk daftar perintah\n");
            free(argbuf);
            return 1;
        }
        free(argbuf);
        return 0;
    }

    if (str_ieq(known, "bantuan") || str_ieq(known, "help")) {
        print_help();
    } else if (str_ieq(known, "daftar")) {
        print_examples();
    } else if (str_ieq(known, "contoh")) {
        if (argbuf[0] == '\0') {
            print_examples();
        } else {
            char *end = NULL;
            long n = strtol(argbuf, &end, 10);
            if (!end || *end != '\0' || n < 1 || n > 4) {
                fprintf(stderr, "contoh: nomor harus 1..4\n");
            } else {
                load_example(r, (int)n);
            }
        }
    } else if (str_ieq(known, "jalankan")) {
        if (argbuf[0] == '\0') {
            repl_run_buffer(r);
        } else if (!run_file_fresh(argbuf)) {
            /* pesan sudah dicetak */
        }
    } else if (str_ieq(known, "muat")) {
        if (argbuf[0] == '\0') {
            fprintf(stderr, "muat: butuh jalur berkas\n");
        } else {
            char *src = NULL;
            size_t len = 0;
            char errbuf[512];
            if (!read_file_bytes(argbuf, &src, &len, errbuf, sizeof(errbuf))) {
                fprintf(stderr, "Fathom error [line 1]: tidak dapat membaca '%s': %s\n",
                        argbuf, errbuf);
            } else {
                sb_reset(&r->buffer);
                sb_append(&r->buffer, src, len);
                printf("dimuat: %s (%d baris) — ketik jalankan\n", argbuf,
                       count_lines(src));
                free(src);
            }
        }
    } else if (str_ieq(known, "simpan")) {
        if (argbuf[0] == '\0') {
            fprintf(stderr, "simpan: butuh jalur berkas\n");
        } else if (r->buffer.len == 0) {
            fprintf(stderr, "simpan: buffer kosong\n");
        } else {
            char errbuf[512];
            if (!write_file_bytes(argbuf, r->buffer.data, r->buffer.len, errbuf,
                                  sizeof(errbuf))) {
                fprintf(stderr, "Fathom error: tidak dapat menulis '%s': %s\n", argbuf,
                        errbuf);
            } else {
                printf("disimpan: %s (%zu bita)\n", argbuf, r->buffer.len);
            }
        }
    } else if (str_ieq(known, "batal") || str_ieq(known, "bersihkan")) {
        sb_reset(&r->buffer);
        printf("buffer dibersihkan\n");
    } else if (str_ieq(known, "reset")) {
        repl_reset(r);
        printf("sesi direset\n");
    } else if (str_ieq(known, "status")) {
        repl_status(r);
    } else if (str_ieq(known, "keluar") || str_ieq(known, "q") ||
               str_ieq(known, "quit") || str_ieq(known, "exit")) {
        r->exit_requested = 1;
    }
    (void)start;
    free(argbuf);
    return 1;
}

/* Proses satu baris REPL. */
/* Perintah yang tetap boleh dipakai untuk keluar dari string multi-baris. */
static int is_string_escape_command(const char *linez) {
    const char *p = linez;
    while (*p == ' ' || *p == '\t') p++;
    if (*p != ':') p = linez;
    if (*p == ':') p++;
    while (*p == ' ' || *p == '\t') p++;
    char word[32];
    size_t n = 0;
    while (*p && *p != ' ' && *p != '\t' && *p != '\n' && *p != '\r' &&
           n + 1 < sizeof(word)) {
        word[n++] = *p++;
    }
    word[n] = '\0';
    return str_ieq(word, "batal") || str_ieq(word, "bersihkan") ||
           str_ieq(word, "reset") || str_ieq(word, "keluar") ||
           str_ieq(word, "quit") || str_ieq(word, "exit") || str_ieq(word, "q");
}

static void repl_feed_line(Repl *r, const char *line, size_t len) {
    /* Baris bisa berupa potongan buffer besar (skrip pipa), jadi perintah
     * harus menerima salinan ber-NUL, bukan penunjuk ke tengah buffer. */
    char *linez = xstrndup(line, len);
    const char *p = linez;
    while (*p == ' ' || *p == '\t') p++;
    int colon = (*p == ':');
    int depth = 0, in_string = 0;
    source_scan(r->buffer.data ? r->buffer.data : "", r->buffer.len, &depth, &in_string);
    int in_block = in_string || depth > 0;
    if (colon) {
        /* Di dalam string multi-baris, baris berawalan ':' adalah teks,
         * kecuali perintah pelarian untuk membatalkan/mengakhiri sesi. */
        if (!in_string || is_string_escape_command(linez)) {
            handle_command(r, linez);
            free(linez);
            return;
        }
    }
    if (!colon && !in_block) {
        char word[64];
        size_t wi = 0;
        const char *q = p;
        while (*q && *q != ' ' && *q != '\t' && *q != '\n' && *q != '\r' &&
               wi + 1 < sizeof(word)) {
            word[wi++] = *q++;
        }
        word[wi] = '\0';
        if (wi > 0 && command_word(word)) {
            handle_command(r, linez);
            free(linez);
            return;
        }
    }
    /* baris sumber */
    sb_append(&r->buffer, line, len);
    if (len == 0 || line[len - 1] != '\n') sb_append_char(&r->buffer, '\n');
    free(linez);
    if (!source_incomplete(r->buffer.data, r->buffer.len)) {
        repl_run_buffer(r);
    }
}

static void repl_banner(void) {
    printf("Fathom C %s — penerjemah bahasa Fathom (.fth)\n", FATHOM_VERSION);
    printf("Ketik bantuan untuk bantuan, contoh untuk daftar contoh, keluar untuk keluar.\n");
    printf("Baris sumber langsung dijalankan; blok multi-baris memakai prompt ...>.\n");
    fflush(stdout);
}

static int repl_loop(Repl *r, int print_banner) {
    if (print_banner) repl_banner();
    char *line = NULL;
    size_t cap = 0;
    for (;;) {
        if (r->interactive) {
            int cont = source_incomplete(r->buffer.data ? r->buffer.data : "", r->buffer.len);
            fputs(cont ? "   ...> " : "fathom> ", stdout);
            fflush(stdout);
        }
        ssize_t n = getline(&line, &cap, stdin);
        if (n < 0) {
            if (r->interactive) printf("\n");
            break;
        }
        repl_feed_line(r, line, (size_t)n);
        if (r->exit_requested) break;
    }
    free(line);
    if (!r->exit_requested && r->buffer.len > 0 &&
        source_incomplete(r->buffer.data ? r->buffer.data : "", r->buffer.len)) {
        /* sumber menggantung di akhir masukan: laporkan galat urai */
        repl_run_buffer(r);
    }
    return 0;
}

/* Apakah masukan pipa dimaksudkan sebagai skrip perintah REPL? */
static int looks_like_command_script(const char *src, size_t len) {
    size_t i = 0;
    while (i < len) {
        size_t line_start = i;
        while (i < len && src[i] != '\n') i++;
        size_t line_end = i;
        if (i < len) i++;
        size_t a = line_start, b = line_end;
        while (a < b && (src[a] == ' ' || src[a] == '\t' || src[a] == '\r')) a++;
        while (b > a && (src[b - 1] == ' ' || src[b - 1] == '\t' || src[b - 1] == '\r')) b--;
        if (a == b) continue;
        if (src[a] == '#') continue;
        if (src[a] == ':') return 1;
        char word[64];
        size_t wi = 0;
        size_t q = a;
        while (q < b && src[q] != ' ' && src[q] != '\t' && wi + 1 < sizeof(word)) {
            word[wi++] = src[q++];
        }
        word[wi] = '\0';
        return command_word(word) != NULL;
    }
    return 0;
}

static int run_command_script(const char *src, size_t len) {
    Repl r;
    repl_init(&r, 0);
    size_t i = 0;
    while (i < len && !r.exit_requested) {
        size_t start = i;
        while (i < len && src[i] != '\n') i++;
        if (i < len) i++;
        repl_feed_line(&r, src + start, i - start);
    }
    if (!r.exit_requested && r.buffer.len > 0 &&
        source_incomplete(r.buffer.data ? r.buffer.data : "", r.buffer.len)) {
        repl_run_buffer(&r);
    }
    repl_free(&r);
    return 0;
}

static int run_piped_stdin(void) {
    char *src = NULL;
    size_t len = 0;
    if (!read_stdin_all(&src, &len)) {
        fprintf(stderr, "Fathom error [line 1]: gagal membaca stdin\n");
        return 1;
    }
    if (!utf8_valid(src, len)) {
        fprintf(stderr, "Fathom error [line 1]: sumber bukan UTF-8 yang valid\n");
        free(src);
        return 1;
    }
    int rc;
    if (looks_like_command_script(src, len)) {
        rc = run_command_script(src, len);
    } else {
        rc = run_source_cli(src, len);
    }
    free(src);
    return rc;
}

static int parse_graphs_only(const char *src, size_t len, char **out, size_t *out_len,
                             LangError *err);

/* Jalankan stdin sebagai satu program, tanpa menebak skrip perintah. */
static int run_stdin_source(void) {
    char *src = NULL;
    size_t len = 0;
    if (!read_stdin_all(&src, &len)) {
        fprintf(stderr, "Fathom error [line 1]: gagal membaca stdin\n");
        return 1;
    }
    if (!utf8_valid(src, len)) {
        fprintf(stderr, "Fathom error [line 1]: sumber bukan UTF-8 yang valid\n");
        free(src);
        return 1;
    }
    int rc = run_source_cli(src, len);
    free(src);
    return rc;
}

/* Cetak deklarasi graf dari stdin sebagai JSON, untuk peramban. */
static int graphs_stdin(void) {
    char *src = NULL;
    size_t len = 0;
    if (!read_stdin_all(&src, &len)) {
        fprintf(stderr, "Fathom error [line 1]: gagal membaca stdin\n");
        return 1;
    }
    if (!utf8_valid(src, len)) {
        fprintf(stderr, "Fathom error [line 1]: sumber bukan UTF-8 yang valid\n");
        free(src);
        return 1;
    }
    LangError err;
    memset(&err, 0, sizeof(err));
    char *json = NULL;
    size_t json_len = 0;
    int ok = parse_graphs_only(src, len, &json, &json_len, &err);
    if (ok) {
        fwrite(json, 1, json_len, stdout);
        fflush(stdout);
    } else {
        report_lang_error(&err);
    }
    free(json);
    free(src);
    return ok ? 0 : 1;
}

/* ------------------------------------------------------------------------- */
/* uji mandiri (tanpa skrip host)                                            */
/* ------------------------------------------------------------------------- */

typedef struct {
    const char *name;
    const char *src;
    const char *expected_out;
    const char *expected_err; /* NULL = harus sukses */
} SelfTest;

static int self_test_case(const SelfTest *t) {
    char *out = NULL;
    size_t out_len = 0;
    LangError err;
    memset(&err, 0, sizeof(err));
    int ok = run_capture(t->src, strlen(t->src), &out, &out_len, &err);
    int pass = 1;
    if (t->expected_err) {
        if (ok) {
            pass = 0;
        } else if (!strstr(err.msg, t->expected_err)) {
            pass = 0;
        }
    } else {
        if (!ok) {
            pass = 0;
        } else if (out_len != strlen(t->expected_out) ||
                   memcmp(out, t->expected_out, out_len) != 0) {
            pass = 0;
        }
    }
    if (pass) {
        printf("ok - %s\n", t->name);
    } else {
        printf("not ok - %s\n", t->name);
        if (ok) {
            printf("  keluaran aktual: %.*s\n", (int)(out_len > 400 ? 400 : out_len), out);
        } else {
            printf("  galat aktual: %s [line %d]\n", err.msg, err.line);
        }
    }
    free(out);
    return pass;
}

static int self_test_persistence(void) {
    Arena arena;
    arena_init(&arena);
    Engine engine;
    engine_init(&engine, &arena);
    Scope scope;
    scope_init(&scope);
    LangError err;
    memset(&err, 0, sizeof(err));
    int pass = 1;
    if (!engine_run_source(&engine, &scope, "tetapkan x = 41", 15, &err)) pass = 0;
    if (pass) {
        if (!engine_run_source(&engine, &scope, "cetak x + 1", 11, &err)) pass = 0;
    }
    if (pass) {
        const char *expect = "42\n";
        if (engine.out.len != 3 || memcmp(engine.out.data, expect, 3) != 0) pass = 0;
    }
    if (pass) {
        printf("ok - REPL mempertahankan variabel antar potongan\n");
    } else {
        printf("not ok - REPL mempertahankan variabel antar potongan\n");
        if (err.msg[0]) printf("  galat: %s\n", err.msg);
    }
    scope_free(&scope);
    engine_free(&engine);
    arena_free(&arena);
    return pass;
}

static int self_test_file(void) {
    char tmpl[] = "/tmp/fathom-selftest-XXXXXX";
    int fd = mkstemp(tmpl);
    if (fd < 0) {
        printf("not ok - baca berkas teks (mkstemp gagal)\n");
        return 0;
    }
    const char *data = "halo fathom";
    ssize_t w = write(fd, data, strlen(data));
    close(fd);
    if (w != (ssize_t)strlen(data)) {
        unlink(tmpl);
        printf("not ok - baca berkas teks (tulis gagal)\n");
        return 0;
    }
    StrBuf src;
    sb_init(&src);
    sb_append_cstr(&src, "cetak panjang(baca(\"");
    sb_append_cstr(&src, tmpl);
    sb_append_cstr(&src, "\"))\ncetak baca(\"");
    sb_append_cstr(&src, tmpl);
    sb_append_cstr(&src, "\")\n");
    char *out = NULL;
    size_t out_len = 0;
    LangError err;
    memset(&err, 0, sizeof(err));
    int ok = run_capture(src.data, src.len, &out, &out_len, &err);
    int pass = ok && out_len == strlen("11\nhalo fathom\n") &&
               memcmp(out, "11\nhalo fathom\n", out_len) == 0;
    if (pass) {
        printf("ok - baca berkas teks\n");
    } else {
        printf("not ok - baca berkas teks\n");
        if (!ok) printf("  galat: %s\n", err.msg);
    }
    free(out);
    sb_free(&src);
    unlink(tmpl);
    return pass;
}


static int self_test_depth_guard(void) {
    int pass = 0;
    /* 9000 suku: parser datar, tetapi evaluasi kiri-dalam melebihi 8192. */
    StrBuf src;
    sb_init(&src);
    sb_append_cstr(&src, "cetak 1");
    for (int i = 0; i < 9000; i++) sb_append_cstr(&src, " + 1");
    sb_append_char(&src, '\n');
    char *out = NULL;
    size_t out_len = 0;
    LangError err;
    memset(&err, 0, sizeof(err));
    int ok = run_capture(src.data, src.len, &out, &out_len, &err);
    if (!ok && strstr(err.msg, "ekspresi terlalu dalam")) {
        printf("ok - batas kedalaman evaluasi ekspresi\n");
        pass++;
    } else {
        printf("not ok - batas kedalaman evaluasi ekspresi\n");
    }
    free(out);
    sb_free(&src);

    /* 1500 tanda kurung bersarang: batas kedalaman parser 1024. */
    sb_init(&src);
    sb_append_cstr(&src, "cetak ");
    for (int i = 0; i < 1500; i++) sb_append_char(&src, '(');
    sb_append_char(&src, '1');
    for (int i = 0; i < 1500; i++) sb_append_char(&src, ')');
    sb_append_char(&src, '\n');
    out = NULL;
    out_len = 0;
    memset(&err, 0, sizeof(err));
    ok = run_capture(src.data, src.len, &out, &out_len, &err);
    if (!ok && strstr(err.msg, "ekspresi terlalu dalam")) {
        printf("ok - batas kedalaman parser ekspresi\n");
        pass++;
    } else {
        printf("not ok - batas kedalaman parser ekspresi\n");
    }
    free(out);
    sb_free(&src);

    /* 3000 blok bersarang masih boleh; 4096 ditolak sebagai kedalaman. */
    sb_init(&src);
    for (int i = 0; i < 3000; i++) sb_append_cstr(&src, "jika benar {\n");
    sb_append_cstr(&src, "cetak 1\n");
    for (int i = 0; i < 3000; i++) sb_append_cstr(&src, "}\n");
    out = NULL;
    out_len = 0;
    memset(&err, 0, sizeof(err));
    ok = run_capture(src.data, src.len, &out, &out_len, &err);
    if (ok && out_len == 2 && memcmp(out, "1\n", 2) == 0) {
        printf("ok - blok bersarang 3000 level\n");
        pass++;
    } else {
        printf("not ok - blok bersarang 3000 level\n");
    }
    free(out);
    sb_free(&src);

    sb_init(&src);
    for (int i = 0; i < STMT_DEPTH_LIMIT; i++) sb_append_cstr(&src, "jika benar {\n");
    sb_append_cstr(&src, "cetak 1\n");
    for (int i = 0; i < STMT_DEPTH_LIMIT; i++) sb_append_cstr(&src, "}\n");
    out = NULL;
    out_len = 0;
    memset(&err, 0, sizeof(err));
    ok = run_capture(src.data, src.len, &out, &out_len, &err);
    if (!ok && strstr(err.msg, "blok bersarang terlalu dalam")) {
        printf("ok - batas kedalaman blok bersarang\n");
        pass++;
    } else {
        printf("not ok - batas kedalaman blok bersarang\n");
    }
    free(out);
    sb_free(&src);
    return pass;
}

static int run_self_test(void) {
    static const SelfTest tests[] = {
        {"BFS kedalaman 2",
         "graf g { a -> b a -> c b -> d c -> d d -> e }\n"
         "jelajahi dari a kedalaman 2 { cetak simpul }\n",
         "a\nb\nc\nd\n", NULL},
        {"kedalaman baku 1", "graf g { a -> b }\njelajahi dari a { cetak simpul }\n",
         "a\nb\n", NULL},
        {"penyaring tidak memangkas",
         "graf g { a -> b a -> c b -> d c -> d d -> e }\n"
         "jelajahi dari a kedalaman 3 jika simpul != \"d\" { cetak simpul }\n",
         "a\nb\nc\ne\n", NULL},
        {"jalur DFS sederhana",
         "graf g { a -> b a -> c b -> d c -> d d -> e }\n"
         "jalur dari a ke e { cetak jalur }\n",
         "[a, b, d, e]\n[a, c, d, e]\n", NULL},
        {"jalur simpul ke dirinya",
         "graf g { a -> b }\njalur dari a ke a { cetak jalur }\n", "[a]\n", NULL},
        {"simpul pada body jalur",
         "graf g { a -> b b -> c }\n"
         "jalur dari a ke c { cetak simpul + \":\" + teks(jalur) }\n",
         "c:[a, b, c]\n", NULL},
        {"bawaan graf",
         "graf g { a -> b a -> c b -> c }\n"
         "cetak panjang(tetangga(g, a))\n"
         "cetak derajat(g, b)\n"
         "cetak ada_sisi(g, b, a)\n"
         "cetak teks(tetangga(g, b))\n",
         "2\n1\nsalah\n[c]\n", NULL},
        {"ekspresi dan indeks",
         "tetapkan dasar = 2\n"
         "cetak 2 + 3 * 4\n"
         "cetak \"n=\" + 7\n"
         "cetak [10, 20, 30][2]\n"
         "cetak panjang(\"atlas\")\n"
         "cetak dasar * 5\n",
         "14\nn=7\n30\n5\n10\n", NULL},
        {"literal dan logika",
         "cetak benar\ncetak salah\ncetak kosong\ncetak !kosong\n"
         "cetak benar == benar\ncetak 1 < 2 && 2 < 3\n",
         "benar\nsalah\nkosong\nbenar\nbenar\nbenar\n", NULL},
        {"pengenal Indonesia",
         "graf jaringan_2 { simpul_awal -> simpul_akhir }\n"
         "cetak derajat(jaringan_2, simpul_awal)\n",
         "1\n", NULL},
        {"simpul berkutip dan telanjang",
         "graf keluarga { \"ada\" -> \"budi\" ada -> citra }\n"
         "cetak derajat(keluarga, ada)\n"
         "cetak tetangga(keluarga, \"ada\")\n",
         "2\n[budi, citra]\n", NULL},
        {"ubah dan selama",
         "tetapkan i = 0\ntetapkan jumlah = 0\n"
         "selama i < 5 { ubah jumlah = jumlah + i ubah i = i + 1 }\n"
         "cetak jumlah\n",
         "10\n", NULL},
        {"jika dan lain",
         "tetapkan n = 7\n"
         "jika n % 2 == 0 maka { cetak \"genap\" } lain { cetak \"ganjil\" }\n",
         "ganjil\n", NULL},
        {"lain jika berantai",
         "tetapkan n = 3\n"
         "jika n > 10 maka { cetak \"besar\" } lain jika n > 5 maka { cetak \"sedang\" } "
         "lain { cetak \"kecil\" }\n",
         "kecil\n", NULL},
        {"fungsi rekursif",
         "fungsi faktorial(n) {\n"
         "  jika n <= 1 maka { kembalikan 1 }\n"
         "  kembalikan n * faktorial(n - 1)\n"
         "}\n"
         "cetak faktorial(5)\ncetak faktorial(0)\n",
         "120\n1\n", NULL},
        {"dua fungsi saling memanggil",
         "fungsi ganjil(n) { jika n == 0 maka { kembalikan salah } kembalikan genap(n - 1) }\n"
         "fungsi genap(n) { jika n == 0 maka { kembalikan benar } kembalikan ganjil(n - 1) }\n"
         "cetak genap(10)\ncetak ganjil(8)\n",
         "benar\nsalah\n", NULL},
        {"ubah global dari fungsi",
         "tetapkan g = 1\nfungsi naik() { ubah g = g + 1 }\nnaik()\nnaik()\ncetak g\n",
         "3\n", NULL},
        {"kembalikan menembus jelajah",
         "graf g { a -> b b -> c }\n"
         "fungsi cari() {\n"
         "  jelajahi dari a kedalaman 3 {\n"
         "    jika simpul == \"b\" maka { kembalikan \"ketemu \" + simpul }\n"
         "  }\n"
         "  kembalikan \"tidak\"\n"
         "}\n"
         "cetak cari()\n",
         "ketemu b\n", NULL},
        {"format angka",
         "cetak 0.1 + 0.2\ncetak 100000000000000000000.0\ncetak 1 / 3\n",
         "0.30000000000000004\n100000000000000000000\n0.3333333333333333\n", NULL},
        {"graf ganda", "graf a { x -> y }\ngraf a { y -> z }\n", NULL, "graf 'a' ganda"},
        {"simpul tak terdefinisi", "graf g { a -> b }\njelajahi dari z { cetak simpul }\n",
         NULL, "simpul 'z' tidak terdefinisi"},
        {"kedalaman negatif", "graf g { a -> b }\njelajahi dari a kedalaman -1 { cetak simpul }\n",
         NULL, "kedalaman harus bilangan bulat non-negatif"},
        {"tanpa graf aktif", "jelajahi dari a { cetak simpul }\n", NULL, "tidak ada graf aktif"},
        {"graf tak tertutup", "graf g {\n", NULL, "blok graf tidak ditutup"},
        {"ubah variabel tak dikenal", "ubah x = 1\n", NULL, "belum dideklarasikan"},
        {"kembalikan di luar fungsi", "kembalikan 1\n", NULL, "hanya berlaku di dalam fungsi"},
        {"jumlah argumen", "fungsi f(a) { kembalikan a }\ncetak f()\n",
         NULL, "mengharapkan 1 argumen"},
        {"fungsi tak dikenal", "cetak tidak_ada()\n", NULL, "fungsi tak dikenal"},
        {"pembagian nol", "cetak 1 / 0\n", NULL, "pembagian dengan nol"},
        {"indeks di luar rentang", "cetak [1, 2][5]\n", NULL, "di luar rentang"},
        {"perulangan tak berujung", "selama benar { }\n", NULL, "perulangan melebihi"},
    };
    int total = (int)(sizeof(tests) / sizeof(tests[0]));
    int pass = 0;
    for (int i = 0; i < total; i++) pass += self_test_case(&tests[i]);
    pass += self_test_persistence();
    pass += self_test_file();
    pass += self_test_depth_guard();
    total += 6;
    printf("\n%d lulus, %d gagal\n", pass, total - pass);
    return pass == total ? 0 : 1;
}

/* ------------------------------------------------------------------------- */
/* server HTTP/1.1 sederhana                                                 */
/* ------------------------------------------------------------------------- */

static const char SERVER_HINT[] =
    "Fathom C — penerjemah bahasa Fathom\n"
    "\n"
    "REPL:   ./fathomc\n"
    "Berkas: ./fathomc run BERKAS.fth\n"
    "API:    /api/health, /api/run, /api/graph, /api/ui\n"
    "Antarmuka fthui/TUI tersedia di ./浏览器/可执行/fathom.\n";

static const char SERVER_UI[] =
    "Fathom C — ringkasan antarmuka\n"
    "antarmuka: REPL terminal, bukan fthui\n"
    "perintah: run, eval, repl, serve, --self-test\n"
    "bahasa: graf, jelajahi, jalur, fungsi, selama, jika, cetak, baca\n";

static size_t find_bytes(const char *hay, size_t hay_len, const char *needle, size_t needle_len) {
    if (needle_len == 0 || hay_len < needle_len) return (size_t)-1;
    for (size_t i = 0; i + needle_len <= hay_len; i++) {
        if (memcmp(hay + i, needle, needle_len) == 0) return i;
    }
    return (size_t)-1;
}

static int send_all(int fd, const char *data, size_t len) {
    size_t off = 0;
    while (off < len) {
        ssize_t n = send(fd, data + off, len - off, 0);
        if (n < 0) {
            if (errno == EINTR) continue;
            return 0;
        }
        if (n == 0) return 0;
        off += (size_t)n;
    }
    return 1;
}

static void http_respond(int fd, const char *status, const char *content_type,
                         const char *extra_name, const char *extra_value, const char *body,
                         size_t body_len) {
    StrBuf head;
    sb_init(&head);
    sb_appendf(&head, "HTTP/1.1 %s\r\n", status);
    sb_appendf(&head, "Content-Type: %s\r\n", content_type);
    sb_appendf(&head, "Content-Length: %zu\r\n", body_len);
    sb_append_cstr(&head, "Connection: close\r\n");
    if (extra_name && extra_value) {
        sb_appendf(&head, "%s: %s\r\n", extra_name, extra_value);
    }
    sb_append_cstr(&head, "\r\n");
    send_all(fd, head.data, head.len);
    if (body_len > 0 && body) send_all(fd, body, body_len);
    sb_free(&head);
}

static void json_escape(StrBuf *b, const char *s, size_t len) {
    for (size_t i = 0; i < len; i++) {
        unsigned char c = (unsigned char)s[i];
        switch (c) {
            case '"': sb_append_cstr(b, "\\\""); break;
            case '\\': sb_append_cstr(b, "\\\\"); break;
            case '\n': sb_append_cstr(b, "\\n"); break;
            case '\r': sb_append_cstr(b, "\\r"); break;
            case '\t': sb_append_cstr(b, "\\t"); break;
            default:
                if (c < 0x20) {
                    sb_appendf(b, "\\u%04x", c);
                } else {
                    sb_append_char(b, (char)c);
                }
                break;
        }
    }
}

static char *graphs_to_json(Engine *e, size_t *out_len) {
    StrBuf b;
    sb_init(&b);
    sb_append_cstr(&b, "{\"ok\":true,\"graphs\":[");
    for (int gi = 0; gi < e->graph_count; gi++) {
        Graph *g = e->graphs[gi];
        if (gi > 0) sb_append_char(&b, ',');
        sb_append_cstr(&b, "{\"name\":\"");
        json_escape(&b, g->name, strlen(g->name));
        sb_append_cstr(&b, "\",\"nodes\":[");
        for (int i = 0; i < g->node_count; i++) {
            if (i > 0) sb_append_char(&b, ',');
            sb_append_char(&b, '"');
            json_escape(&b, g->nodes[i], strlen(g->nodes[i]));
            sb_append_char(&b, '"');
        }
        sb_append_cstr(&b, "],\"edges\":[");
        for (int i = 0; i < g->edge_count; i++) {
            if (i > 0) sb_append_char(&b, ',');
            sb_append_char(&b, '[');
            sb_append_char(&b, '"');
            json_escape(&b, g->nodes[g->edges[i].from], strlen(g->nodes[g->edges[i].from]));
            sb_append_cstr(&b, "\",\"");
            json_escape(&b, g->nodes[g->edges[i].to], strlen(g->nodes[g->edges[i].to]));
            sb_append_cstr(&b, "\"]");
        }
        sb_append_cstr(&b, "]}");
    }
    sb_append_cstr(&b, "]}");
    return sb_take(&b, out_len);
}

/* Parse hanya deklarasi graf pada tingkat atas, lalu keluarkan JSON. */
static int parse_graphs_only(const char *src, size_t len, char **out, size_t *out_len,
                             LangError *err) {
    Arena arena;
    arena_init(&arena);
    Engine engine;
    engine_init(&engine, &arena);
    Program program;
    int ok = parse_program(&arena, src, len, &program, err);
    if (ok) {
        for (int i = 0; i < program.len; i++) {
            if (program.stmts[i]->kind == ST_GRAPH) {
                if (!exec_graph_stmt(&engine, program.stmts[i], err)) {
                    ok = 0;
                    break;
                }
            }
        }
    }
    if (ok) {
        *out = graphs_to_json(&engine, out_len);
    }
    engine_free(&engine);
    arena_free(&arena);
    return ok;
}

typedef struct {
    char *method;
    char *path;
    char *body;
    size_t body_len;
} HttpRequest;

static void http_request_free(HttpRequest *r) {
    free(r->method);
    free(r->path);
    free(r->body);
    memset(r, 0, sizeof(*r));
}

static int read_http_request(int fd, HttpRequest *out, char *errbuf, size_t errsz) {
    StrBuf raw;
    sb_init(&raw);
    char chunk[4096];
    size_t header_end = (size_t)-1;
    const size_t MAX_HEADER = 64 * 1024;
    const size_t MAX_BODY = 8 * 1024 * 1024;
    while (header_end == (size_t)-1) {
        if (raw.len > MAX_HEADER) {
            snprintf(errbuf, errsz, "headers too large");
            sb_free(&raw);
            return 0;
        }
        ssize_t n = recv(fd, chunk, sizeof(chunk), 0);
        if (n < 0) {
            if (errno == EINTR) continue;
            snprintf(errbuf, errsz, "read failed: %s", strerror(errno));
            sb_free(&raw);
            return 0;
        }
        if (n == 0) {
            snprintf(errbuf, errsz, "connection closed before headers");
            sb_free(&raw);
            return 0;
        }
        sb_append(&raw, chunk, (size_t)n);
        header_end = find_bytes(raw.data, raw.len, "\r\n\r\n", 4);
    }
    if (header_end > MAX_HEADER) {
        snprintf(errbuf, errsz, "headers too large");
        sb_free(&raw);
        return 0;
    }

    char *head = xstrndup(raw.data, header_end);
    char *save = NULL;
    char *line = strtok_r(head, "\r\n", &save);
    if (!line) {
        snprintf(errbuf, errsz, "missing request line");
        free(head);
        sb_free(&raw);
        return 0;
    }
    char method[32], path[2048], version[32];
    version[0] = '\0';
    int fields = sscanf(line, "%31s %2047s %31s", method, path, version);
    if (fields < 2) {
        snprintf(errbuf, errsz, "missing request line");
        free(head);
        sb_free(&raw);
        return 0;
    }
    if (fields < 3) snprintf(version, sizeof(version), "HTTP/1.1");
    if (strncmp(version, "HTTP/1.", 7) != 0) {
        snprintf(errbuf, errsz, "unsupported HTTP version");
        free(head);
        sb_free(&raw);
        return 0;
    }

    size_t content_length = 0;
    while ((line = strtok_r(NULL, "\r\n", &save)) != NULL) {
        char *colon = strchr(line, ':');
        if (!colon) continue;
        *colon = '\0';
        char *key = line;
        while (*key == ' ' || *key == '\t') key++;
        char *kend = key + strlen(key);
        while (kend > key && (kend[-1] == ' ' || kend[-1] == '\t')) *--kend = '\0';
        char *val = colon + 1;
        while (*val == ' ' || *val == '\t') val++;
        char *vend = val + strlen(val);
        while (vend > val && (vend[-1] == ' ' || vend[-1] == '\t')) *--vend = '\0';
        if (str_ieq(key, "content-length")) {
            char *end = NULL;
            errno = 0;
            unsigned long long n = strtoull(val, &end, 10);
            if (!end || *end != '\0' || errno == ERANGE) {
                snprintf(errbuf, errsz, "invalid Content-Length");
                free(head);
                sb_free(&raw);
                return 0;
            }
            content_length = (size_t)n;
        }
    }
    free(head);

    if (content_length > MAX_BODY) {
        snprintf(errbuf, errsz, "body too large");
        sb_free(&raw);
        return 0;
    }

    size_t body_start = header_end + 4;
    StrBuf body;
    sb_init(&body);
    if (raw.len > body_start) sb_append(&body, raw.data + body_start, raw.len - body_start);
    while (body.len < content_length) {
        ssize_t n = recv(fd, chunk, sizeof(chunk), 0);
        if (n < 0) {
            if (errno == EINTR) continue;
            snprintf(errbuf, errsz, "read body failed: %s", strerror(errno));
            sb_free(&raw);
            sb_free(&body);
            return 0;
        }
        if (n == 0) {
            snprintf(errbuf, errsz, "connection closed mid-body");
            sb_free(&raw);
            sb_free(&body);
            return 0;
        }
        sb_append(&body, chunk, (size_t)n);
    }
    sb_free(&raw);

    size_t blen;
    char *bbuf = sb_take(&body, &blen);
    if (blen > content_length) blen = content_length;
    if (bbuf) bbuf[blen] = '\0';

    out->method = xstrdup(method);
    out->path = xstrdup(path);
    out->body = bbuf;
    out->body_len = blen;
    return 1;
}

static void handle_http_connection(int fd) {
    HttpRequest req;
    memset(&req, 0, sizeof(req));
    char errbuf[256];
    if (!read_http_request(fd, &req, errbuf, sizeof(errbuf))) {
        StrBuf b;
        sb_init(&b);
        sb_appendf(&b, "bad request: %s\n", errbuf);
        http_respond(fd, "400 Bad Request", "text/plain; charset=utf-8", NULL, NULL, b.data,
                     b.len);
        sb_free(&b);
        return;
    }

    char *question = strchr(req.path, '?');
    if (question) *question = '\0';

    if (strcmp(req.method, "GET") == 0 && strcmp(req.path, "/") == 0) {
        http_respond(fd, "200 OK", "text/plain; charset=utf-8", NULL, NULL, SERVER_HINT,
                     strlen(SERVER_HINT));
    } else if (strcmp(req.method, "GET") == 0 && strcmp(req.path, "/api/health") == 0) {
        http_respond(fd, "200 OK", "text/plain; charset=utf-8", NULL, NULL, "ok", 2);
    } else if (strcmp(req.method, "GET") == 0 && strcmp(req.path, "/api/ui") == 0) {
        http_respond(fd, "200 OK", "text/plain; charset=utf-8", "X-Frontend", "fathom-c",
                     SERVER_UI, strlen(SERVER_UI));
    } else if (strcmp(req.method, "POST") == 0 && strcmp(req.path, "/api/run") == 0) {
        if (!utf8_valid(req.body, req.body_len)) {
            const char *msg = "Fathom error [line 1]: sumber bukan UTF-8 yang valid\n";
            http_respond(fd, "200 OK", "text/plain; charset=utf-8", "X-Lang-Status", "error",
                         msg, strlen(msg));
        } else {
            char *out = NULL;
            size_t out_len = 0;
            LangError err;
            memset(&err, 0, sizeof(err));
            int ok = run_capture(req.body, req.body_len, &out, &out_len, &err);
            if (ok) {
                http_respond(fd, "200 OK", "text/plain; charset=utf-8", "X-Lang-Status", "ok",
                             out ? out : "", out_len);
            } else {
                StrBuf b;
                sb_init(&b);
                sb_appendf(&b, "Fathom error [line %d]: %s\n", err.line, err.msg);
                http_respond(fd, "200 OK", "text/plain; charset=utf-8", "X-Lang-Status",
                             "error", b.data, b.len);
                sb_free(&b);
            }
            free(out);
        }
    } else if (strcmp(req.method, "POST") == 0 && strcmp(req.path, "/api/graph") == 0) {
        if (!utf8_valid(req.body, req.body_len)) {
            const char *json =
                "{\"ok\":false,\"error\":\"sumber bukan UTF-8 yang valid\"}";
            http_respond(fd, "200 OK", "application/json; charset=utf-8", NULL, NULL, json,
                         strlen(json));
        } else {
            char *json = NULL;
            size_t json_len = 0;
            LangError err;
            memset(&err, 0, sizeof(err));
            int ok = parse_graphs_only(req.body, req.body_len, &json, &json_len, &err);
            if (ok) {
                http_respond(fd, "200 OK", "application/json; charset=utf-8", NULL, NULL, json,
                             json_len);
            } else {
                StrBuf b;
                sb_init(&b);
                sb_append_cstr(&b, "{\"ok\":false,\"error\":\"");
                char msg[2200];
                snprintf(msg, sizeof(msg), "Fathom error [line %d]: %s", err.line, err.msg);
                json_escape(&b, msg, strlen(msg));
                sb_append_cstr(&b, "\"}");
                http_respond(fd, "200 OK", "application/json; charset=utf-8", NULL, NULL,
                             b.data, b.len);
                sb_free(&b);
            }
            free(json);
        }
    } else {
        const char *msg = "not found\n";
        http_respond(fd, "404 Not Found", "text/plain; charset=utf-8", NULL, NULL, msg,
                     strlen(msg));
    }

    http_request_free(&req);
}

static int serve_command(int port) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        fprintf(stderr, "Fathom error [line 1]: cannot bind 127.0.0.1:%d: %s\n", port,
                strerror(errno));
        return 1;
    }
    int one = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons((uint16_t)port);
    inet_pton(AF_INET, "127.0.0.1", &addr.sin_addr);
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        fprintf(stderr, "Fathom error [line 1]: cannot bind 127.0.0.1:%d: %s\n", port,
                strerror(errno));
        close(fd);
        return 1;
    }
    if (listen(fd, 16) != 0) {
        fprintf(stderr, "Fathom error [line 1]: cannot listen on 127.0.0.1:%d: %s\n", port,
                strerror(errno));
        close(fd);
        return 1;
    }
    printf("Fathom C API at http://127.0.0.1:%d\n", port);
    fflush(stdout);

    for (;;) {
        struct sockaddr_in peer;
        socklen_t peer_len = sizeof(peer);
        int client = accept(fd, (struct sockaddr *)&peer, &peer_len);
        if (client < 0) {
            if (errno == EINTR) continue;
            continue;
        }
        struct timeval tv;
        tv.tv_sec = 5;
        tv.tv_usec = 0;
        setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
        handle_http_connection(client);
        close(client);
    }
    close(fd);
    return 0;
}

/* ------------------------------------------------------------------------- */
/* CLI utama                                                                 */
/* ------------------------------------------------------------------------- */

static void usage(void) {
    printf("Fathom C %s — penerjemah bahasa Fathom (.fth)\n", FATHOM_VERSION);
    printf("\n");
    printf("penggunaan:\n");
    printf("  fathomc                     REPL interaktif (klik dua kali dari Finder)\n");
    printf("  fathomc repl                paksa REPL meski stdin berupa pipa\n");
    printf("  fathomc run <file.fth>      jalankan berkas sumber\n");
    printf("  fathomc run -               jalankan sumber dari stdin\n");
    printf("  fathomc --run-stdin         jalankan sumber dari stdin\n");
    printf("  fathomc eval '<source>'     jalankan teks sumber\n");
    printf("  fathomc --graphs            cetak graf dari stdin sebagai JSON\n");
    printf("  fathomc serve [port]        layani API /api/* (bawaan 8120)\n");
    printf("  fathomc --self-test         uji mandiri di dalam biner\n");
    printf("  fathomc --help              tampilkan bantuan ini\n");
    printf("\n");
    printf("contoh:\n");
    printf("  fathomc\n");
    printf("  fathomc run 示例/keluarga.fth\n");
    printf("  fathomc eval 'graf g { a -> b } jelajahi dari a { cetak simpul }'\n");
    printf("  fathomc serve 8120\n");
}

static int parse_port_arg(const char *text, int *out) {
    char *end = NULL;
    errno = 0;
    long n = strtol(text, &end, 10);
    if (errno == ERANGE || !end || *end != '\0' || n < 0 || n > 65535) return 0;
    *out = (int)n;
    return 1;
}

static char *join_args(int argc, char **argv, int start) {
    StrBuf b;
    sb_init(&b);
    for (int i = start; i < argc; i++) {
        if (i > start) sb_append_char(&b, ' ');
        sb_append_cstr(&b, argv[i]);
    }
    size_t len;
    char *out = sb_take(&b, &len);
    (void)len;
    return out;
}

static void init_ctype_locale(void) {
    const char *loc = setlocale(LC_CTYPE, "");
    if (!loc || strcmp(loc, "C") == 0 || strcmp(loc, "POSIX") == 0) {
        if (!setlocale(LC_CTYPE, "UTF-8")) setlocale(LC_CTYPE, "C.UTF-8");
    }
}

int main(int argc, char **argv) {
    init_ctype_locale();
    signal(SIGPIPE, SIG_IGN);

    if (argc <= 1) {
        if (isatty(STDIN_FILENO)) {
            Repl r;
            repl_init(&r, 1);
            int rc = repl_loop(&r, 1);
            repl_free(&r);
            return rc;
        }
        return run_piped_stdin();
    }

    const char *cmd = argv[1];
    if (strcmp(cmd, "-h") == 0 || strcmp(cmd, "--help") == 0 || strcmp(cmd, "help") == 0) {
        usage();
        return 0;
    }
    if (strcmp(cmd, "--version") == 0 || strcmp(cmd, "-V") == 0) {
        printf("Fathom C %s\n", FATHOM_VERSION);
        return 0;
    }
    if (strcmp(cmd, "--self-test") == 0) {
        return run_self_test();
    }
    if (strcmp(cmd, "--run-stdin") == 0) {
        return run_stdin_source();
    }
    if (strcmp(cmd, "--graphs") == 0) {
        return graphs_stdin();
    }
    if (strcmp(cmd, "repl") == 0) {
        int interactive = isatty(STDIN_FILENO);
        Repl r;
        repl_init(&r, interactive);
        int rc = repl_loop(&r, interactive);
        repl_free(&r);
        return rc;
    }
    if (strcmp(cmd, "run") == 0) {
        if (argc < 3) {
            fprintf(stderr, "Fathom error [line 1]: 'run' memerlukan jalur berkas\n");
            usage();
            return 1;
        }
        if (strcmp(argv[2], "-") == 0) return run_stdin_source();
        return run_file_cli(argv[2]);
    }
    if (strcmp(cmd, "eval") == 0) {
        if (argc < 3) {
            fprintf(stderr, "Fathom error [line 1]: 'eval' memerlukan argumen sumber\n");
            usage();
            return 1;
        }
        char *source = join_args(argc, argv, 2);
        int rc = run_source_cli(source, strlen(source));
        free(source);
        return rc;
    }
    if (strcmp(cmd, "serve") == 0) {
        int port = DEFAULT_PORT;
        if (argc >= 3) {
            if (!parse_port_arg(argv[2], &port)) {
                fprintf(stderr, "Fathom error [line 1]: port tidak valid '%s'\n", argv[2]);
                return 1;
            }
        } else {
            const char *env = getenv("FATHOM_PORT");
            if (env && *env) {
                int p;
                if (parse_port_arg(env, &p)) port = p;
            }
        }
        return serve_command(port);
    }
    if (strcmp(cmd, "-") == 0) {
        return run_piped_stdin();
    }
    if (strcmp(cmd, "ui") == 0 || strcmp(cmd, "browser") == 0 ||
        strcmp(cmd, "render") == 0) {
        fprintf(stderr,
                "Fathom error [line 1]: perintah '%s' hanya tersedia di "
                "./浏览器/可执行/fathom; fathomc menyediakan REPL, run, eval, serve\n",
                cmd);
        return 1;
    }
    if (cmd[0] == '-') {
        fprintf(stderr, "Fathom error [line 1]: perintah tak dikenal '%s'\n", cmd);
        usage();
        return 1;
    }
    /* Jalan pintas: fathomc BERKAS.fth */
    return run_file_cli(cmd);
}
