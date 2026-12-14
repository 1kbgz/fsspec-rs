#include <fsspec/fsspec.h>
#include <string.h>

fsspec_status write_from_c(const char *url, const char *value) {
    fsspec_fs *fs;
    fsspec_string path;
    fsspec_status status = fsspec_url_to_fs(url, strlen(url), NULL, &fs, &path);
    if (status != FSSPEC_OK) return status;

    status = fsspec_fs_pipe_file(fs, path.data, path.len, (const uint8_t *)value, strlen(value));
    fsspec_string_free(path);
    fsspec_fs_release(fs);
    return status;
}
