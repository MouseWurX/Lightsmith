"""A stand-in for the ssl module, which the box doesn't have (it has no network). Enough for imports to work."""
import enum
import socket as _s


class SSLError(OSError):
    pass


class SSLCertVerificationError(SSLError, ValueError):
    pass


class SSLWantReadError(SSLError):
    pass


class SSLWantWriteError(SSLError):
    pass


class SSLZeroReturnError(SSLError):
    pass


class SSLEOFError(SSLError):
    pass


class SSLSyscallError(SSLError):
    pass


CertificateError = SSLCertVerificationError


class VerifyMode(enum.IntEnum):
    CERT_NONE = 0
    CERT_OPTIONAL = 1
    CERT_REQUIRED = 2


class TLSVersion(enum.IntEnum):
    MINIMUM_SUPPORTED = -2
    SSLv3 = 768
    TLSv1 = 769
    TLSv1_1 = 770
    TLSv1_2 = 771
    TLSv1_3 = 772
    MAXIMUM_SUPPORTED = -1


class Purpose(enum.Enum):
    SERVER_AUTH = 1
    CLIENT_AUTH = 2


CERT_NONE, CERT_OPTIONAL, CERT_REQUIRED = VerifyMode
PROTOCOL_SSLv23 = PROTOCOL_TLS = 2
PROTOCOL_TLSv1, PROTOCOL_TLSv1_1, PROTOCOL_TLSv1_2 = 3, 4, 5
PROTOCOL_TLS_CLIENT, PROTOCOL_TLS_SERVER = 16, 17
OP_ALL = OP_NO_SSLv2 = OP_NO_SSLv3 = OP_NO_COMPRESSION = OP_NO_TICKET = OP_NO_TLSv1 = OP_NO_TLSv1_1 = 0
OP_NO_TLSv1_2 = OP_NO_TLSv1_3 = OP_CIPHER_SERVER_PREFERENCE = OP_SINGLE_DH_USE = OP_SINGLE_ECDH_USE = 0
VERIFY_X509_STRICT = VERIFY_X509_PARTIAL_CHAIN = VERIFY_DEFAULT = 0
HAS_SNI = HAS_ALPN = HAS_NEVER_CHECK_COMMON_NAME = True
OPENSSL_VERSION = "OpenSSL 3.0.0 (stand-in)"
OPENSSL_VERSION_NUMBER = 0x30000000
OPENSSL_VERSION_INFO = (3, 0, 0, 0, 0)


class SSLObject:
    pass


class SSLSession:
    pass


class MemoryBIO:
    pass


class SSLSocket(_s.socket):
    pass


class SSLContext:
    verify_mode = CERT_NONE
    check_hostname = False
    options = verify_flags = 0
    minimum_version = maximum_version = None

    def __init__(self, protocol=PROTOCOL_TLS):
        self.protocol = protocol

    def __getattr__(self, name):
        if name.startswith("__"):
            raise AttributeError(name)
        return lambda *a, **k: None

    def wrap_socket(self, *a, **k):
        raise SSLError("there is no network in this box")


def create_default_context(*a, **k):
    return SSLContext()


_create_unverified_context = _create_default_https_context = create_default_context


def get_default_verify_paths():
    return None


def match_hostname(cert, hostname):
    return None
