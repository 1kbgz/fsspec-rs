"""Backend-specific keyword arguments accepted by the Python filesystems."""

from dataclasses import dataclass, field
from operator import index
from sys import maxsize
from typing import TYPE_CHECKING, Annotated, SupportsFloat, SupportsIndex, TypedDict, dataclass_transform

try:
    import pydantic
except ModuleNotFoundError as exc:
    if exc.name != "pydantic":
        raise
    pydantic = None

_PYDANTIC_V2 = pydantic is not None and pydantic.VERSION.startswith("2.")


@dataclass_transform(frozen_default=True, kw_only_default=True, field_specifiers=(field,))
def _options(cls):
    if _PYDANTIC_V2:
        from pydantic import ConfigDict
        from pydantic.dataclasses import dataclass as validated

        config = ConfigDict(strict=True, extra="forbid", hide_input_in_errors=True)
        return validated(cls, config=config, frozen=True, kw_only=True)
    return dataclass(cls, frozen=True, kw_only=True)


@_options
class MemoryFileSystemOptions:
    """Options for the shared in-memory store."""


@_options
class LocalFileSystemOptions:
    """Options for local paths."""

    auto_mkdir: bool = False

    def __post_init__(self):
        if not isinstance(self.auto_mkdir, bool):
            raise TypeError("auto_mkdir must be a bool")


@_options
class GitFileSystemOptions:
    """Repository and revision to open after resolving URL and path aliases."""

    path: str = "."
    ref: str = "HEAD"
    writable: bool = False

    def __post_init__(self):
        if not isinstance(self.path, str) or not isinstance(self.ref, str):
            raise TypeError("path and ref must be strings")
        if not isinstance(self.writable, bool):
            raise TypeError("writable must be a bool")


# Rust Duration rounds to nanoseconds and stores seconds in a u64.
_MIN_TIMEOUT = 0.5e-9
_TIMEOUT_LIMIT = float(2**64)
_MAX_RETRIES = 2 * maxsize + 1  # usize::MAX


def _normalize_index(value):
    # Accept integer-like objects supported by PyO3, but keep bool for strict validation.
    if isinstance(value, SupportsIndex) and not isinstance(value, bool):
        return index(value)
    return value


if _PYDANTIC_V2 and not TYPE_CHECKING:
    from pydantic import BeforeValidator, Field

    # Pydantic needs typing_extensions.TypedDict on Python 3.11.
    from typing_extensions import TypedDict

    _Timeout = Annotated[float, Field(ge=_MIN_TIMEOUT, lt=_TIMEOUT_LIMIT, allow_inf_nan=False)]
    _Retries = Annotated[int, Field(ge=0, le=_MAX_RETRIES), BeforeValidator(_normalize_index)]
else:
    _Timeout = float
    _Retries = int


class S3ClientOptions(TypedDict, total=False):
    """Transport settings. Timeouts are in seconds."""

    connect_timeout: _Timeout
    request_timeout: _Timeout
    max_retries: _Retries
    conditional_multipart: bool


if _PYDANTIC_V2 and not TYPE_CHECKING:
    S3ClientOptions.__pydantic_config__ = {"extra": "forbid", "strict": True}


def _credential():
    return field(default=None, repr=False, metadata={"json_schema_extra": {"writeOnly": True}})


@_options
class S3FileSystemOptions:
    """Options for one bucket, before native credential and region discovery."""

    bucket: str = field(metadata={"pattern": "^[^/]+$"})
    key: str | None = _credential()
    secret: str | None = _credential()
    endpoint_url: str | None = None
    region: str | None = None
    token: str | None = _credential()
    anon: bool = False
    client_options: S3ClientOptions | None = None
    profile: str | None = None

    if _PYDANTIC_V2 and not TYPE_CHECKING:

        @pydantic.model_validator(mode="wrap")
        @classmethod
        def _redact_errors(cls, data, handler):
            # hide_input_in_errors only affects the printed error. A cross-field
            # failure also puts all constructor arguments in errors() and json().
            try:
                return handler(data)
            except pydantic.ValidationError as exc:
                errors = exc.errors()
                for error in errors:
                    error["input"] = "<redacted>"
                raise pydantic.ValidationError.from_exception_data(exc.title, errors, hide_input=True) from None

    def __post_init__(self):
        if not _PYDANTIC_V2:
            self._validate_fields()
        credentials = any(x is not None for x in (self.key, self.secret, self.token))
        if self.profile is not None and (not self.profile.strip() or self.anon or credentials):
            raise ValueError("profile must be nonempty and cannot be combined with anonymous or static credentials")
        if not self.anon and credentials and (self.key is None or self.secret is None):
            raise ValueError("S3 credentials require both key and secret")

    def _validate_fields(self):
        if not isinstance(self.bucket, str) or not self.bucket or "/" in self.bucket:
            raise ValueError("expected one nonempty bucket name")
        if not isinstance(self.anon, bool):
            raise TypeError("anon must be a bool")
        for name in ("key", "secret", "token", "profile", "endpoint_url", "region"):
            value = getattr(self, name)
            if value is not None and not isinstance(value, str):
                raise TypeError(f"{name} must be a string")
        if self.client_options is None:
            return
        if not isinstance(self.client_options, dict):
            raise TypeError("client_options must be a dict")
        options = self.client_options.copy()
        for name, value in self.client_options.items():
            if name in ("connect_timeout", "request_timeout"):
                if isinstance(value, bool) or not isinstance(value, (SupportsFloat, SupportsIndex)):
                    raise TypeError(f"{name} must be numeric")
                seconds = float(value)
                if not _MIN_TIMEOUT <= seconds < _TIMEOUT_LIMIT:
                    raise ValueError(f"{name} must be representable as a positive duration")
                options[name] = seconds
            elif name == "max_retries":
                retries = _normalize_index(value)
                if type(retries) is not int or not 0 <= retries <= _MAX_RETRIES:
                    raise ValueError("max_retries must be a nonnegative integer that fits in usize")
                options["max_retries"] = retries
            elif name == "conditional_multipart":
                if not isinstance(value, bool):
                    raise TypeError("conditional_multipart must be a bool")
            else:
                raise ValueError(f"unknown S3 client option: {name}")
        object.__setattr__(self, "client_options", options)
