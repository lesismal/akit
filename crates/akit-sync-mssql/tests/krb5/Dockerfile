# An MIT Kerberos KDC for the SQL Server client's Kerberos interop (fit's test/sync/krb5;
# crates/akit-sync-mssql/tests/mssql.sh builds it): the realm AKIT.TEST, AES keys only, its
# keytabs written to /keytabs (see kdc.sh).
FROM debian:bookworm-slim
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
	krb5-kdc krb5-admin-server krb5-user && rm -rf /var/lib/apt/lists/*
COPY kdc.sh /kdc.sh
EXPOSE 88
ENTRYPOINT ["/bin/sh", "/kdc.sh"]
