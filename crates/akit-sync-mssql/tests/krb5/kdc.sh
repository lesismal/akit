#!/bin/sh
# The KDC's start (fit's test/sync/krb5/kdc.sh): the realm AKIT.TEST made once, with
#
#   akituser                         password KRB5_PASSWORD, pre-authentication required
#   akitkt                           a random key, its keytab /keytabs/akitkt.keytab
#   MSSQLSvc/mssql.fit.test:1433     a random key, its keytab /keytabs/mssql.keytab
#
# every key AES (aes256-cts and aes128-cts); then krb5kdc in the foreground. The SPN's host is
# the SQL Server container's host name (mssql.sh's, the name its certificate has).
set -eu
REALM=AKIT.TEST
cat >/etc/krb5.conf <<EOC
[libdefaults]
	default_realm = $REALM
[realms]
	$REALM = {
		kdc = localhost
		admin_server = localhost
	}
EOC
mkdir -p /etc/krb5kdc
cat >/etc/krb5kdc/kdc.conf <<EOC
[kdcdefaults]
	kdc_ports = 88
	kdc_tcp_ports = 88
[realms]
	$REALM = {
		supported_enctypes = aes256-cts-hmac-sha1-96:normal aes128-cts-hmac-sha1-96:normal
		master_key_type = aes256-cts-hmac-sha1-96
		max_life = 10h
	}
EOC
if [ ! -f /var/lib/krb5kdc/principal ]; then
	kdb5_util create -s -r $REALM -P akit-master-key >/dev/null
	kadmin.local -q "addprinc +requires_preauth -pw ${KRB5_PASSWORD:-Akit-krb5-pw} akituser" >/dev/null
	kadmin.local -q "addprinc -randkey akitkt" >/dev/null
	kadmin.local -q "addprinc -randkey MSSQLSvc/mssql.fit.test:1433" >/dev/null
	mkdir -p /keytabs
	kadmin.local -q "ktadd -k /keytabs/akitkt.keytab akitkt" >/dev/null
	kadmin.local -q "ktadd -k /keytabs/mssql.keytab MSSQLSvc/mssql.fit.test:1433" >/dev/null
	chmod 644 /keytabs/*
fi
echo "KDC ready"
exec krb5kdc -n
