/* Native plugin inventory and mutations, shared by Android and the watch UI. */
#define NATIVE_SLOT_COUNT 32u
#define NATIVE_LIST_PAGE 16u
#define NATIVE_LIST_OP 0x67u
#define NATIVE_CHANGE_OP 0x68u
#define NATIVE_STATUS_OP 0x69u
#define NATIVE_ENABLE 1u
#define NATIVE_DISABLE 2u
#define NATIVE_DELETE 3u
#define NATIVE_LOAD 4u

struct native_plugin_info {
    char id[33];
    char name[49];
    uint8_t state; /* 0 enabled, 1 disabled, 2 deletion pending */
};

static uint8_t native_fs_busy;
static const char native_root[] = "/data/chaos/plugins";
static const char native_index[] = "/data/chaos/plugins/index.txt";
static const char native_temp[] = "/data/chaos/plugins/.native-meta.tmp";
extern void chaos_native_plugin_retired(uint32_t slot);
extern uint32_t chaos_native_live_queue(uint32_t slot, const uint8_t *id, uint32_t length);
extern uint32_t chaos_native_live_status(uint32_t slot);

static int native_lock(void) {
    return !__atomic_test_and_set(&native_fs_busy, __ATOMIC_ACQUIRE);
}
static void native_unlock(void) {
    __atomic_clear(&native_fs_busy, __ATOMIC_RELEASE);
}

int chaos_native_fs_lock(void) { return native_lock(); }
void chaos_native_fs_unlock(void) { native_unlock(); }
static void native_directory(char *path, uint32_t slot, int retired) {
    char leaf[] = ".deleted-00";
    leaf[9] = '0' + slot / 10;
    leaf[10] = '0' + slot % 10;
    ccp_path(path, native_root, retired ? leaf : leaf + 9);
}

static const char *native_value(const char *manifest, const char *key, uint32_t *length) {
    for (const char *line = manifest; *line;) {
        const char *end = line;
        while (*end && *end != '\n' && *end != '\r') ++end;
        const char *value = line;
        const char *part = key;
        while (value < end && *part && *value == *part) { ++value; ++part; }
        if (!*part && value < end && *value == '=') {
            *length = (uint32_t)(end - value - 1);
            return value + 1;
        }
        line = end;
        while (*line == '\n' || *line == '\r') ++line;
    }
    *length = 0;
    return 0;
}

static int native_read_info(const char *dir, struct native_plugin_info *info) {
    char path[128], manifest[513];
    ccp_path(path, dir, "plugin.cfg");
    int fd = cc_io_open(path, CC_IO_READ);
    if (fd < 0) return ccf_status_from_err(fd);
    int n = cc_io_read(fd, manifest, sizeof(manifest) - 1u);
    int closed = cc_io_close(fd);
    if (n <= 0 || closed < 0) return CCF_ST_IO;
    manifest[n] = 0;
    uint32_t len;
    const char *kind = native_value(manifest, "kind", &len);
    if (len != 6 || kind[0] != 'n' || kind[1] != 'a' || kind[2] != 't' ||
        kind[3] != 'i' || kind[4] != 'v' || kind[5] != 'e') return CCF_ST_NOTFOUND;
    const char *id = native_value(manifest, "id", &len);
    if (len < 1 || len > 32 || id[0] < 'a' || id[0] > 'z') return CCF_ST_BAD;
    ccf_copy_bytes((uint8_t *)info->id, (const uint8_t *)id, len);
    info->id[len] = 0;
    const char *name = native_value(manifest, "name", &len);
    if (!len || len > 48) return CCF_ST_BAD;
    ccf_copy_bytes((uint8_t *)info->name, (const uint8_t *)name, len);
    info->name[len] = 0;
    return CCF_ST_OK;
}

static int native_info(uint32_t slot, struct native_plugin_info *info) {
    if (!slot || slot > NATIVE_SLOT_COUNT || !info) return CCF_ST_BAD;
    char dir[80], path[128];
    native_directory(dir, slot, 0);
    int status = native_read_info(dir, info);
    if (status == CCF_ST_NOTFOUND) {
        struct cc_stat current;
        if (cc_io_stat(dir, &current) != -2) return status;
        native_directory(dir, slot, 1);
        status = native_read_info(dir, info);
        if (status == CCF_ST_OK) info->state = 2;
        return status;
    }
    if (status != CCF_ST_OK) return status;
    ccp_path(path, dir, "disabled");
    struct cc_stat marker;
    int rc = cc_io_stat(path, &marker);
    if (rc < 0 && rc != -2) return ccf_status_from_err(rc);
    info->state = rc == 0 && !marker.is_dir && marker.size > 0;
    return CCF_ST_OK;
}

static void ccp_native_committed(uint32_t slot) {
    struct native_plugin_info info;
    if (native_info(slot, &info) == CCF_ST_OK && info.state == 0)
        (void)chaos_native_live_queue(slot, (const uint8_t *)info.id, ccf_strlen(info.id));
}

int chaos_native_plugin_info(uint32_t slot, struct native_plugin_info *info) {
    if (!native_lock()) return CCF_ST_BUSY;
    int result = native_info(slot, info);
    native_unlock();
    return result;
}

static int native_replace(const char *path, const uint8_t *bytes, uint32_t length) {
    int fd = cc_io_open(native_temp, CC_IO_WRITE | CC_IO_CREATE | CC_IO_TRUNC);
    if (fd < 0) return ccf_status_from_err(fd);
    int written = ccp_write_all(fd, bytes, length);
    int synced = cc_io_sync(fd);
    int closed = cc_io_close(fd);
    if (written || synced < 0 || closed < 0 || cc_io_rename(native_temp, path) < 0) {
        cc_io_remove(native_temp);
        return CCF_ST_IO;
    }
    return CCF_ST_OK;
}

static int native_forget_index(uint32_t slot) {
    if (slot > 8) return CCF_ST_OK;
    uint8_t index[128];
    int fd = cc_io_open(native_index, CC_IO_READ);
    if (fd == -2) return CCF_ST_OK;
    if (fd < 0) return ccf_status_from_err(fd);
    int n = cc_io_read(fd, index, sizeof(index));
    int64_t size = cc_io_size(fd);
    int closed = cc_io_close(fd);
    if (n != (int)sizeof(index) || size != (int64_t)sizeof(index) || closed < 0) return CCF_ST_IO;
    int changed = 0;
    for (uint32_t i = 0; i < sizeof(index); i += 16) {
        uint8_t *row = index + i;
        if (row[0] != '0' || row[1] != '0' + slot) continue;
        if (row[2] != ' ' || row[15] != '\n') return CCF_ST_IO;
        for (uint32_t j = 0; j < 16; ++j) row[j] = ' ';
        changed = 1;
    }
    if (!changed) return CCF_ST_OK;
    return native_replace(native_index, index, sizeof(index));
}

/* Bundle entries are flat. Keep the manifest until cleanup finishes so a
 * reconnect can identify and retry a retired slot. Never traverse subdirs. */
static int native_remove_files(const char *dir, int remove_files) {
    char path[CC_PATH_MAX + 80];
    for (;;) {
        void *handle = cc_io_opendir(dir);
        if (!handle) return CCF_ST_IO;
        struct cc_dirent entry;
        int next, found = 0;
        while ((next = cc_io_readdir(handle, &entry)) == 0) {
            if (!ccf_strcmp(entry.name, ".") || !ccf_strcmp(entry.name, "..") ||
                !ccf_strcmp(entry.name, "plugin.cfg")) continue;
            if (entry.is_dir) { next = -21; break; }
            for (const char *p = entry.name; *p; ++p) {
                if (*p == '/' || *p == '\\') { next = -22; break; }
            }
            if (next < 0) break;
            if (remove_files) { found = 1; break; }
        }
        int closed = cc_io_closedir(handle);
        if (next < 0 || closed < 0) return CCF_ST_IO;
        if (!remove_files) return CCF_ST_OK;
        if (!found) break;
        ccp_path(path, dir, entry.name);
        int rc = cc_io_remove(path);
        if (rc < 0 && rc != -2) return ccf_status_from_err(rc);
    }
    ccp_path(path, dir, "plugin.cfg");
    int rc = cc_io_remove(path);
    if (rc < 0 && rc != -2) return ccf_status_from_err(rc);
    return ccf_status_from_err(cc_io_rmdir(dir));
}

static int native_finish_delete(uint32_t slot, const char *retired) {
    int status = native_forget_index(slot);
    if (status != CCF_ST_OK) return status;
    return native_remove_files(retired, 1);
}

static int native_change(uint32_t slot, uint32_t action, const char *expected_id) {
    struct native_plugin_info info;
    if (action < NATIVE_ENABLE || action > NATIVE_LOAD || !expected_id) return CCF_ST_BAD;
    int status = native_info(slot, &info);
    if (status != CCF_ST_OK) return status;
    if (ccf_strcmp(info.id, expected_id)) return CCF_ST_SEQUENCE;
    if (action == NATIVE_LOAD) {
        if (info.state != 0) return CCF_ST_BUSY;
        return chaos_native_live_queue(slot, (const uint8_t *)info.id, ccf_strlen(info.id))
            ? CCF_ST_OK : CCF_ST_UNSUPPORTED;
    }
    char dir[80], path[128];
    native_directory(dir, slot, 0);
    if (action != NATIVE_DELETE) {
        if (info.state == 2) return CCF_ST_BUSY;
        uint8_t disabled = 1;
        ccp_path(path, dir, "disabled");
        int rc = native_replace(path, &disabled, action == NATIVE_DISABLE);
        if (rc == CCF_ST_OK && action == NATIVE_ENABLE)
            (void)chaos_native_live_queue(slot, (const uint8_t *)info.id, ccf_strlen(info.id));
        return rc;
    }
    native_directory(path, slot, 1);
    if (info.state != 2) {
        status = native_remove_files(dir, 0);
        if (status != CCF_ST_OK) return status;
        struct cc_stat existing;
        if (cc_io_stat(path, &existing) != -2) return CCF_ST_BUSY;
        int rc = cc_io_rename(dir, path);
        if (rc < 0) return ccf_status_from_err(rc);
        chaos_native_plugin_retired(slot);
    }
    return native_finish_delete(slot, path);
}

int chaos_native_plugin_change(uint32_t slot, uint32_t action, const char *expected_id) {
    if (!native_lock()) return CCF_ST_BUSY;
    int result = native_change(slot, action, expected_id);
    native_unlock();
    return result;
}

static void native_recover(void) {
    for (uint32_t slot = 1; slot <= 8; ++slot) {
        struct native_plugin_info info;
        char dir[80], retired[80];
        struct cc_stat st;
        native_directory(dir, slot, 0);
        native_directory(retired, slot, 1);
        if (cc_io_stat(retired, &st) != 0 || !st.is_dir || cc_io_stat(dir, &st) != -2) continue;
        if (native_read_info(retired, &info) == CCF_ST_OK)
            (void)native_finish_delete(slot, retired);
        else
            (void)cc_io_rmdir(retired); /* Empty tombstone left after successful cleanup. */
    }
}

static void native_dispatch(uint8_t op, uint16_t req, const uint8_t *p, uint32_t n) {
    if (!android_client) { ccf_send(op, req, CCF_ST_UNSUPPORTED, 0, 0); return; }
    if (op == NATIVE_STATUS_OP) {
        if (!ccf_client_allowed(0)) { ccf_send(op, req, CCF_ST_ACCESS, 0, 0); return; }
        if (n < 2 || n > 32) { ccf_send(op, req, CCF_ST_BAD, 0, 0); return; }
        char id[33];
        for (uint32_t i = 0; i < n; ++i) {
            uint8_t c = p[i];
            if (!((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-')) {
                ccf_send(op, req, CCF_ST_BAD, 0, 0); return;
            }
            id[i] = c;
        }
        id[n] = 0;
        if (!native_lock()) { ccf_send(op, req, CCF_ST_BUSY, 0, 0); return; }
        uint8_t result = 0;
        for (uint32_t slot = 1; slot <= NATIVE_SLOT_COUNT; ++slot) {
            struct native_plugin_info info;
            if (native_info(slot, &info) != CCF_ST_OK || info.state != 0 || ccf_strcmp(info.id, id)) continue;
            result = chaos_native_live_status(slot);
            break;
        }
        native_unlock();
        ccf_send(op, req, CCF_ST_OK, &result, 1);
        return;
    }
    if (op == NATIVE_LIST_OP) {
        if (!ccf_client_allowed(1)) { ccf_send(op, req, CCF_ST_ACCESS, 0, 0); return; }
        if (n != 1 || !p[0] || p[0] > NATIVE_SLOT_COUNT) { ccf_send(op, req, CCF_ST_BAD, 0, 0); return; }
        if (!native_lock()) { ccf_send(op, req, CCF_ST_BUSY, 0, 0); return; }
        static uint8_t out[1 + NATIVE_LIST_PAGE * (4 + 32 + 48)];
        uint32_t used = 1, slot = p[0], end = slot + NATIVE_LIST_PAGE;
        for (; slot < end && slot <= NATIVE_SLOT_COUNT; ++slot) {
            struct native_plugin_info info;
            if (native_info(slot, &info) != CCF_ST_OK) continue;
            uint32_t id = ccf_strlen(info.id), name = ccf_strlen(info.name);
            out[used++] = slot;
            out[used++] = info.state;
            out[used++] = id;
            out[used++] = name;
            ccf_copy_bytes(out + used, (const uint8_t *)info.id, id); used += id;
            ccf_copy_bytes(out + used, (const uint8_t *)info.name, name); used += name;
        }
        out[0] = slot <= NATIVE_SLOT_COUNT ? slot : 0;
        native_unlock();
        ccf_send(op, req, CCF_ST_OK, out, used);
        return;
    }
    if (n < 3 || n > 34 || p[1] < NATIVE_ENABLE || p[1] > NATIVE_LOAD) {
        ccf_send(op, req, CCF_ST_BAD, 0, 0); return;
    }
    if (!ccf_client_allowed(p[1] == NATIVE_DELETE ? 4 : 2)) { ccf_send(op, req, CCF_ST_ACCESS, 0, 0); return; }
    char expected_id[33];
    for (uint32_t i = 2; i < n; ++i) {
        uint8_t c = p[i];
        if (!((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-')) {
            ccf_send(op, req, CCF_ST_BAD, 0, 0); return;
        }
        expected_id[i-2] = c;
    }
    expected_id[n-2] = 0;
    int status = chaos_native_plugin_change(p[0], p[1], expected_id);
    ccf_send(op, req, status, 0, 0);
}
