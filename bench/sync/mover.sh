	# akit, added to fit's run.sh by akit's bench/sync/overlay.sh (akit's bench/sync/README.md):
	# akit at the ref asked for, from the image AKIT_IMAGE, or (akit-base) at another, from
	# AKIT_BASE_IMAGE, for a same-run comparison of two builds; its config is fit's without the
	# Admin API and pprof (configs/akit), so nothing binds a port and no profile is taken.
	akit | akit-base)
		if [ ! -f "$here/configs/akit/$sc.conf" ]; then
			echo "run.sh: akit does not run $sc yet" >&2
			return 1
		fi
		img=${AKIT_IMAGE:?akit needs AKIT_IMAGE}
		[ "$1" = akit-base ] && img=${AKIT_BASE_IMAGE:?akit-base needs AKIT_BASE_IMAGE}
		vol=""
		case $sc in files | files-loki) vol="-v $PREFIX-data:/data" ;; esac
		# shellcheck disable=SC2086
		run_d "$1" --cpuset-cpus "$MOVER_CPUS" $vol -v "$here/configs/akit/$sc.conf:/etc/akit/akit.conf:ro" \
			-e MYSQL_PASSWORD=$PW -e PG_PASSWORD=$PW -e RABBITMQ_PASSWORD=$PW -e MSSQL_PASSWORD=$PW -e INFLUX_TOKEN=$PW \
			"$img" akit run -c /etc/akit/akit.conf
		containers=$PREFIX-$1
		;;
