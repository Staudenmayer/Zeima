# Keycloak with the Zeima event listener (keycloak/listener): the standard image plus one JAR in
# providers/, plus the theme and the realm.
FROM docker.io/library/maven:3.10.0-eclipse-temurin-27@sha256:a83dca2f65c72ace081f55a63231adbd6d88741caa4fdc68f7d5c9e450d1070c AS listener
WORKDIR /build
COPY listener/pom.xml .
RUN mvn -q -B dependency:go-offline
COPY listener/src src
RUN mvn -q -B package -DskipTests

FROM quay.io/keycloak/keycloak:26.8.2-4@sha256:b12c63c23040beff917078db3d32acfefae21383dc96362cd4b47dd7a9e3ec43
COPY --from=listener /build/target/zeima-keycloak-listener.jar /opt/keycloak/providers/
# The theme and the realm are part of the image, so it also runs where nothing can be mounted
# (Kubernetes, the air-gapped bundle). The compose files mount the same files over them, which
# lets a change take effect without a rebuild during development.
COPY themes/zeima /opt/keycloak/themes/zeima
COPY realm-zeima.json /opt/keycloak/data/import/realm-zeima.json
