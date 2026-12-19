# API versioning and compatibility

New public REST routes belong under `/v1`. Existing unversioned routes remain supported while clients migrate; breaking changes require a new major API prefix. Additive response fields and new optional parameters are compatible changes. Deprecations should include a removal date and migration guidance in the OpenAPI description.
