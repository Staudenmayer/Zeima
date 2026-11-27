{{- define "zeima.name" -}}{{ .Release.Name }}{{- end -}}

{{- define "zeima.labels" -}}
app.kubernetes.io/part-of: zeima
app.kubernetes.io/managed-by: {{ .Release.Service }}
helm.sh/chart: {{ .Chart.Name }}-{{ .Chart.Version }}
{{- end -}}

{{- define "zeima.url.host" -}}{{ . | trimPrefix "https://" | trimPrefix "http://" | trimSuffix "/" }}{{- end -}}

{{- define "zeima.secretName" -}}
{{- if .Values.secrets.existingSecret }}{{ .Values.secrets.existingSecret }}{{ else }}{{ .Release.Name }}-secrets{{ end -}}
{{- end -}}

{{- define "zeima.dbHost" -}}
{{- if .Values.postgres.enabled }}{{ .Release.Name }}-postgres{{ else }}{{ required "externalDatabase.host is required when postgres.enabled is false" .Values.externalDatabase.host }}{{ end -}}
{{- end -}}

{{- /* Where the migration Job connects: past a pooler, when there is one. */ -}}
{{- define "zeima.directDbHost" -}}
{{- if and (not .Values.postgres.enabled) .Values.externalDatabase.directHost }}{{ .Values.externalDatabase.directHost }}{{ else }}{{ include "zeima.dbHost" . }}{{ end -}}
{{- end -}}

{{- define "zeima.directDbPort" -}}
{{- if and (not .Values.postgres.enabled) .Values.externalDatabase.directPort }}{{ .Values.externalDatabase.directPort }}{{ else }}{{ .Values.externalDatabase.port }}{{ end -}}
{{- end -}}

{{- define "zeima.apiImage" -}}
{{ .Values.api.image.repository }}:{{ .Values.api.image.tag | default .Chart.AppVersion }}
{{- end -}}

{{- /* One secret value: what was given, else what the last release had, else a new random one. */ -}}
{{- define "zeima.secretValue" -}}
{{- $root := index . 0 -}}
{{- $key := index . 1 -}}
{{- $given := index . 2 -}}
{{- $existing := lookup "v1" "Secret" $root.Release.Namespace (printf "%s-secrets" $root.Release.Name) -}}
{{- if $given }}{{ $given }}
{{- else if and $existing (hasKey $existing.data $key) }}{{ index $existing.data $key | b64dec }}
{{- else }}{{ randAlphaNum 40 }}{{ end -}}
{{- end -}}

{{- /* The migration Job can run before the FIRST install only when what it needs exists outside the release: an external database and your own Secret. Otherwise (bundled PostgreSQL, generated secrets) it runs on upgrades only. */ -}}
{{- define "zeima.migrateOnInstall" -}}
{{- if and (not .Values.postgres.enabled) .Values.secrets.existingSecret }}true{{ end -}}
{{- end -}}

{{- /* "true" when the API copies migrate when they start: the Job is switched off, or this is a first install that the Job cannot serve. */ -}}
{{- define "zeima.migrateInApi" -}}
{{- if or (not .Values.api.migrationJob.enabled) (and .Release.IsInstall (not (include "zeima.migrateOnInstall" .))) }}true{{ else }}false{{ end -}}
{{- end -}}
